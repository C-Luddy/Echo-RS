//! One frame of one script. Nothing here looks through a list whose length the file decides without counting it as
//! work, and nothing goes on once the work is used up.

use std::collections::HashMap;

use crate::host::{Act, Call, Event, Host};
use crate::limits::Limits;
use crate::ops::{self, Lazy, Letters, Own};
use crate::program::{
    Address, Arg, CALLS_OUT, Do, Keeper, Kind, NOWHERE, Node, On, PARAMS, Program, Span, Start,
};
use crate::value::{Text, TextId, Value};

const NOBODY: u32 = u32::MAX;
const NO_START: u16 = u16::MAX;
/// Most events scripts can send each other in one frame.
const MOST_SENT: usize = 4096;
/// What one name costs in the lists by which scripts find each other: an entry, its list, and the lists' spare room.
const INDEX_BYTES: usize = 160;

/// "At this step, since then."
#[derive(Clone, Copy)]
struct Thread {
    step: u32,
    arrived: i64,
    spawned: i64,
    /// The body this thread waits for: a round of a loop or a function.
    waits: u32,
    /// The body this thread is part of.
    body: u32,
    /// Rounds done, clips begun or events heard at this step.
    count: i32,
    /// Which round of a loop this thread belongs to.
    round: i32,
    sender: u64,
    start: u16,
    /// Bodies inside each other.
    depth: u8,
    /// The thread that waits for its body runs it, not the frame.
    nested: bool,
}

const IDLE: Thread = Thread {
    step: NOWHERE,
    arrived: 0,
    spawned: 0,
    waits: NOBODY,
    body: NOBODY,
    count: 0,
    round: 0,
    sender: Event::NOBODY,
    start: NO_START,
    depth: 0,
    nested: false,
};

/// A round of a loop or a call of a function. It ends when its last thread has ended, forks too.
#[derive(Clone, Copy)]
struct Body {
    params: [Value; PARAMS],
    /// The body whose `params` its threads see: its own for a function, the one around it for a loop.
    scope: u32,
    alive: u32,
    first: u32,
    /// The thread that waits for it here, or who waits in another script.
    owner: u32,
    reply: Option<Reply>,
}

const NO_BODY: Body = Body {
    params: [Value::None; PARAMS],
    scope: NOBODY,
    alive: 0,
    first: NOBODY,
    owner: NOBODY,
    reply: None,
};

/// Who waits for a function of another script.
#[derive(Clone, Copy)]
pub(crate) struct Reply {
    pub script: u32,
    thread: u32,
}

/// A call to another script, delivered when the frame ends.
pub(crate) struct CallOut {
    pub actor: Option<u64>,
    pub component: Option<u64>,
    pub function: u64,
    pub args: [Value; PARAMS],
    pub reply: Option<Reply>,
}

/// An event from a script to others, delivered when the frame ends.
pub(crate) struct Sent {
    pub event: Event,
    pub to: Option<u64>,
    pub component: Option<u64>,
}

/// Which places are taken. Finds the lowest free one, and the next taken one, 64 at a time.
struct Seats {
    taken: Box<[u64]>,
    count: usize,
}

impl Seats {
    fn new(count: usize) -> Seats {
        Seats {
            taken: vec![0; count.div_ceil(64)].into(),
            count,
        }
    }

    fn take(&mut self) -> Option<u32> {
        let (k, word) = self
            .taken
            .iter_mut()
            .enumerate()
            .find(|(_, w)| **w != u64::MAX)?;
        let seat = k * 64 + word.trailing_ones() as usize;
        if seat >= self.count {
            return None;
        }
        *word |= 1 << (seat % 64);
        Some(seat as u32)
    }

    fn give(&mut self, seat: u32) {
        if let Some(word) = self.taken.get_mut(seat as usize / 64) {
            *word &= !(1 << (seat % 64));
        }
    }

    fn next(&self, from: u32) -> Option<u32> {
        let first = from as usize / 64;
        let mut keep = u64::MAX << (from % 64);
        for (k, word) in self.taken.iter().enumerate().skip(first) {
            let word = word & keep;
            if word != 0 {
                return Some(k as u32 * 64 + word.trailing_zeros());
            }
            keep = u64::MAX;
        }
        None
    }
}

/// One running copy of a program.
pub(crate) struct Script {
    pub id: u32,
    pub actor: u64,
    pub module: u64,
    pub optional: bool,
    values: Box<[Value]>,
    /// Those of the program first, then one for every text input a function can have.
    texts: Box<[Text]>,
    threads: Box<[Thread]>,
    busy: Seats,
    bodies: Box<[Body]>,
    rooms: Seats,
    /// Threads of each start, for its limit.
    of_start: Box<[u32]>,
    results: Box<[[Value; PARAMS]]>,
    counters: Box<[u32]>,
    from_players: Vec<Event>,
    from_server: Vec<Event>,
    pub calls_out: Vec<CallOut>,
    seed: u64,
    started: bool,
    /// Nothing happens in here before this time unless somebody calls. 0: look again next frame.
    wake: i64,
    work: u32,
    cap: u32,
    /// Work others did for this script between its frames.
    owed: u32,
    faults: usize,
    fault_times: [i64; 16],
    pub fault_text: String,
    pub stopped: bool,
    pub dropped: u32,
}

impl Script {
    pub fn bytes<H>(p: &Program<H>, limits: &Limits) -> usize {
        size_of::<Script>()
            + p.threads * (size_of::<Thread>() + size_of::<Body>() + 1)
            + p.values.len() * size_of::<Value>()
            + p.texts_running() * size_of::<Text>()
            + p.calls * size_of::<[Value; PARAMS]>()
            + (p.starts.len() + p.counters) * size_of::<u32>()
            + p.calls_out * size_of::<CallOut>()
            + p.names() * INDEX_BYTES
            + if p.listeners.is_empty() {
                0
            } else {
                2 * limits.events_waiting * size_of::<Event>()
            }
    }

    pub fn new<H>(p: &Program<H>, id: u32, seed: u64) -> Script {
        let mut texts = p.texts.to_vec();
        texts.resize(p.texts_running(), Text::EMPTY);
        Script {
            id,
            actor: 0,
            module: 0,
            optional: false,
            values: p.values.clone(),
            texts: texts.into(),
            threads: vec![IDLE; p.threads].into(),
            busy: Seats::new(p.threads),
            bodies: vec![NO_BODY; p.threads].into(),
            rooms: Seats::new(p.threads),
            of_start: vec![0; p.starts.len()].into(),
            results: vec![[Value::None; PARAMS]; p.calls].into(),
            counters: vec![0; p.counters].into(),
            from_players: Vec::new(),
            from_server: Vec::new(),
            calls_out: Vec::with_capacity(p.calls_out),
            seed: seed.max(1),
            started: false,
            wake: 0,
            work: 0,
            cap: 0,
            owed: 0,
            faults: 0,
            fault_times: [i64::MIN; 16],
            fault_text: String::new(),
            stopped: false,
            dropped: 0,
        }
    }

    pub fn player_event(&mut self, event: Event, limits: &Limits) {
        Self::queue(&mut self.from_players, &mut self.dropped, event, limits);
    }

    pub fn event(&mut self, event: Event, limits: &Limits) {
        Self::queue(&mut self.from_server, &mut self.dropped, event, limits);
    }

    fn queue(to: &mut Vec<Event>, dropped: &mut u32, event: Event, limits: &Limits) {
        if to.len() < limits.events_waiting {
            to.push(event);
        } else {
            *dropped = dropped.saturating_add(1);
        }
    }

    pub fn has_work(&self, now: i64) -> bool {
        let asleep = self.started && now < self.wake && self.owed == 0;
        !(self.stopped || asleep && self.from_players.is_empty() && self.from_server.is_empty())
    }

    pub fn fault(&mut self, now: i64, limits: &Limits) {
        let most = limits.faults.clamp(1, self.fault_times.len());
        if let Some(time) = self.fault_times.get_mut(self.faults % most) {
            *time = now;
        }
        self.faults += 1;
        let oldest = self
            .fault_times
            .get(self.faults % most)
            .copied()
            .unwrap_or(i64::MIN);
        self.stopped = self.faults >= most && now.saturating_sub(oldest) <= limits.fault_memory_us;
    }

    pub fn faulted_at(&self, now: i64) -> bool {
        self.fault_times.contains(&now)
    }

    pub fn value(&self, variable: usize) -> Value {
        self.values.get(variable).copied().unwrap_or_default()
    }

    pub fn text(&self, value: Value) -> Text {
        match value {
            Value::Text(id) => self
                .texts
                .get(id.0 as usize)
                .copied()
                .unwrap_or(Text::EMPTY),
            _ => Text::EMPTY,
        }
    }

    fn put_text(&mut self, id: TextId, text: Text) {
        if let Some(place) = self.texts.get_mut(id.0 as usize) {
            *place = text;
        }
    }

    /// Writes a variable, turned into its type. `text` is the text behind `value`, if it is one.
    pub fn assign(&mut self, variable: usize, value: Value, text: Text) {
        let Some(place) = self.values.get_mut(variable) else {
            return;
        };
        let mut own_text = None;
        *place = match *place {
            Value::None => Value::None,
            Value::Int(_) => Value::Int(value.int()),
            Value::Real(_) => Value::Real(value.real()),
            Value::Flag(_) => Value::Flag(value.flag()),
            Value::Symbol(_) => Value::Symbol(value.symbol()),
            Value::Vector(_) => Value::Vector(value.vector()),
            Value::Text(id) => {
                own_text = Some(id);
                Value::Text(id)
            }
        };
        if let Some(id) = own_text {
            self.put_text(id, text);
        }
        self.wake = 0;
    }

    /// A parameter to keep: a text gets copied to the place that belongs to its keeper.
    fn keep<H>(
        &mut self,
        p: &Program<H>,
        keeper: Keeper,
        k: usize,
        value: Value,
        text: impl FnOnce(&Script) -> Text,
    ) -> Value {
        if !matches!(value, Value::Text(_)) {
            return value;
        }
        match p.text_place(keeper, k) {
            Some(place) => {
                let text = text(self);
                self.put_text(place, text);
                Value::Text(place)
            }
            None => Value::None,
        }
    }

    fn arm(&mut self, now: i64, thread: Thread) -> Option<u32> {
        if thread.step == NOWHERE {
            return None;
        }
        self.work += 1;
        self.wake = 0;
        let t = self.busy.take()?;
        if let Some(place) = self.threads.get_mut(t as usize) {
            *place = Thread {
                arrived: now,
                spawned: now,
                ..thread
            };
        }
        if let Some(count) = self.of_start.get_mut(usize::from(thread.start)) {
            *count = count.saturating_add(1);
        }
        Some(t)
    }

    /// Begins a function for another script. False if it can't: nobody shall wait for its end then.
    pub fn called<H>(
        &mut self,
        p: &Program<H>,
        now: i64,
        step: u32,
        call: &CallOut,
        texts: &[Text; PARAMS],
    ) -> bool {
        if step == NOWHERE || self.stopped {
            return false;
        }
        let Some(b) = self.rooms.take() else {
            return false;
        };
        let Some(first) = self.arm(
            now,
            Thread {
                step,
                body: b,
                ..IDLE
            },
        ) else {
            self.rooms.give(b);
            return false;
        };
        self.owed = self.owed.saturating_add(2);
        let mut params = call.args;
        for (k, (param, text)) in params.iter_mut().zip(texts).enumerate() {
            *param = self.keep(p, Keeper::Body(b), k, *param, |_| *text);
        }
        if let Some(body) = self.bodies.get_mut(b as usize) {
            *body = Body {
                params,
                scope: b,
                alive: 1,
                first,
                owner: NOBODY,
                reply: call.reply,
            };
        }
        true
    }

    /// The function this thread called in another script has ended.
    pub fn answered(&mut self, reply: Reply) {
        if let Some(thread) = self.threads.get_mut(reply.thread as usize) {
            thread.count = 2;
            self.wake = 0;
        }
    }

    /// This script got stopped: whoever waits for one of its functions goes on.
    pub fn let_go(&mut self, replies: &mut Vec<Reply>) {
        replies.extend(self.bodies.iter_mut().filter_map(|b| b.reply.take()));
    }

    /// A number from 0 to n - 1.
    fn draw(&mut self, n: u64) -> u64 {
        let mut x = self.seed;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.seed = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D) % n.max(1)
    }
}

/// What all scripts of a map share while a frame runs.
pub(crate) struct Shared {
    pub now: i64,
    pub delta: i64,
    /// Values already worked out in the look with this number. Only one script looks at a time.
    known: Vec<(u32, Value)>,
    look: u32,
    /// The inputs of the engine steps being asked right now.
    inputs: Vec<Value>,
    looks: u32,
    /// The host's time is used up.
    pub late: bool,
    /// It was used up in the middle of handing out an event, which is finished first.
    late_after: bool,
    pub sent: Vec<Sent>,
    pub replies: Vec<Reply>,
    /// Which scripts have a start or a wait for an event.
    pub listeners: HashMap<u64, Vec<u32>>,
    /// Which script on an object has a variable, by the variable's hash.
    pub variables: HashMap<(u64, u64), Vec<(u32, u16)>>,
}

impl Shared {
    pub fn new(most_values: usize) -> Shared {
        Shared {
            now: 0,
            delta: 0,
            known: vec![(0, Value::None); most_values],
            look: 0,
            inputs: Vec::with_capacity(4096),
            looks: 0,
            late: false,
            late_after: false,
            sent: Vec::new(),
            replies: Vec::new(),
            listeners: HashMap::new(),
            variables: HashMap::new(),
        }
    }

    pub fn bytes(most_values: usize) -> usize {
        most_values * size_of::<(u32, Value)>() + 4096 * size_of::<Value>()
    }
}

/// What came of looking at a thread's step.
enum Look {
    Go(u32),
    Wait,
    /// First run this thread, which is part of the body it waits for.
    Run(u32),
}

pub(crate) struct Frame<'a, H> {
    pub script: &'a mut Script,
    /// The other scripts of the map.
    pub before: &'a mut [Script],
    pub after: &'a mut [Script],
    pub shared: &'a mut Shared,
    pub program: &'a Program<H>,
    pub host: &'a mut H,
    pub limits: &'a Limits,
    /// The thread that is looked at, NOBODY for the condition of a start.
    pub thread: u32,
    pub sender: u64,
    pub delivering: bool,
}

impl<H: Host> Frame<'_, H> {
    /// Runs the script with at most `left` units of work. Returns what it used.
    pub fn run(mut self, left: u32) -> u32 {
        let now = self.shared.now;
        let own_work = self.limits.script_work;
        self.script.wake = i64::MAX;
        let mut for_players = 0;
        if self.script.started && !self.script.from_players.is_empty() {
            self.script.work = 0;
            self.script.cap = self.limits.player_work.min(left);
            let mut events = std::mem::take(&mut self.script.from_players);
            self.hand_out(&mut events, self.limits.player_work);
            self.script.from_players = events;
            for_players = self.script.work;
        }
        self.script.work = std::mem::take(&mut self.script.owed);
        self.script.cap = own_work.min(left.saturating_sub(for_players));
        if !self.script.started {
            self.script.started = true;
            for on in [On::Init, On::Start] {
                for (k, start) in self
                    .program
                    .starts
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.on == on)
                {
                    self.script.arm(
                        now,
                        Thread {
                            step: start.step,
                            start: k as u16,
                            ..IDLE
                        },
                    );
                }
            }
        }
        if !self.script.from_server.is_empty() {
            let mut events = std::mem::take(&mut self.script.from_server);
            self.hand_out(&mut events, own_work);
            self.script.from_server = events;
        }
        let mut from = 0;
        while let Some(t) = self.script.busy.next(from) {
            if self.over() {
                break;
            }
            if self
                .script
                .threads
                .get(t as usize)
                .is_some_and(|t| !t.nested)
            {
                self.run_thread(t);
            }
            from = t + 1;
        }
        if self.over() {
            self.script.wake = 0;
        }
        // With less than its own share left, it was the map that did too much.
        if self.script.work > self.script.cap
            && self.script.cap == own_work
            && !self.script.faulted_at(now)
        {
            self.script.fault(now, self.limits);
        }
        for_players.saturating_add(self.script.work)
    }

    fn over(&self) -> bool {
        self.shared.late || self.script.work > self.script.cap
    }

    /// Hands out events until the work is used up. What is left over is dropped if the script used up its full share,
    /// else it waits for the next frame.
    fn hand_out(&mut self, events: &mut Vec<Event>, full_share: u32) {
        let mut done = 0;
        for event in events.iter() {
            if self.over() {
                break;
            }
            self.deliver(*event);
            done += 1;
        }
        if done < events.len() && !self.shared.late && self.script.cap == full_share {
            self.script.dropped = self
                .script
                .dropped
                .saturating_add((events.len() - done) as u32);
            events.clear();
        } else {
            events.drain(..done);
        }
    }

    /// Hands out one event. The host's clock can't stop this halfway: some starts would hear the event and some never.
    fn deliver(&mut self, event: Event) {
        self.delivering = true;
        self.reach_listeners(event);
        self.delivering = false;
        self.shared.late |= std::mem::take(&mut self.shared.late_after);
    }

    /// An event reaches the threads that wait for it, then the starts.
    fn reach_listeners(&mut self, event: Event) {
        self.script.work += 1;
        let p = self.program;
        let Some(listener) = p.listeners.get(&event.name) else {
            return;
        };
        if listener.waits {
            let mut from = 0;
            while let Some(t) = self.script.busy.next(from) {
                self.script.work += u32::from(t % 4 == 0);
                if self.over() {
                    return;
                }
                let step = self
                    .script
                    .threads
                    .get(t as usize)
                    .and_then(|t| p.steps.get(t.step as usize));
                if let Some(Do::WaitEvent { event: name, actor }) = step.map(|s| &s.what) {
                    if *name == event.name && self.fits(*actor, event.sender, t, event.sender) {
                        if let Some(thread) = self.script.threads.get_mut(t as usize) {
                            thread.count = 1;
                            self.script.wake = 0;
                        }
                    }
                }
                from = t + 1;
            }
        }
        for k in &listener.starts {
            self.script.work += 1;
            if self.over() {
                return;
            }
            let Some(start) = p.starts.get(usize::from(*k)) else {
                continue;
            };
            if self.wants(start, *k, event) && !self.over() {
                self.script.arm(
                    self.shared.now,
                    Thread {
                        step: start.step,
                        sender: event.sender,
                        start: *k,
                        ..IDLE
                    },
                );
            }
        }
    }

    fn wants(&mut self, start: &Start, k: u16, event: Event) -> bool {
        let began = self
            .script
            .of_start
            .get(usize::from(k))
            .copied()
            .unwrap_or(0);
        began < start.limit
            && self.fits(start.actor, event.sender, NOBODY, event.sender)
            && self.fits(start.component, event.module, NOBODY, event.sender)
            && (start.gate == Arg::None || {
                self.look_from(NOBODY, event.sender);
                self.get(start.gate).flag()
            })
    }

    /// Whether a filter lets this one through. As in the game, a variable that holds "nobody" lets only events about
    /// nobody through, not all of them.
    fn fits(&mut self, filter: Arg, who: u64, thread: u32, sender: u64) -> bool {
        filter == Arg::None || {
            self.look_from(thread, sender);
            self.get(filter).symbol() == who
        }
    }

    /// Runs a thread until it waits or ends. Loops and calls run their bodies in here too: a thread that waits for a
    /// body is climbed back to when the body's thread has stopped. No recursion, so nesting costs no stack.
    fn run_thread(&mut self, root: u32) {
        let mut t = root;
        loop {
            let mut body = self
                .script
                .threads
                .get(t as usize)
                .map_or(NOBODY, |t| t.body);
            match self.look(t) {
                None => return,
                Some(Look::Run(inner)) => {
                    t = inner;
                    continue;
                }
                Some(Look::Go(step)) if self.go(t, step) => continue,
                Some(Look::Go(_) | Look::Wait) => {}
            }
            loop {
                if t == root {
                    return;
                }
                let Some(around) = self.script.bodies.get(body as usize) else {
                    return;
                };
                t = around.owner;
                if around.alive == 0 {
                    break;
                }
                body = self
                    .script
                    .threads
                    .get(t as usize)
                    .map_or(NOBODY, |t| t.body);
            }
        }
    }

    fn is_once(&self, start: u16) -> bool {
        self.program
            .starts
            .get(usize::from(start))
            .is_some_and(|s| s.once)
    }

    /// Moves a thread on. False: it has ended.
    fn go(&mut self, t: u32, step: u32) -> bool {
        let Some(thread) = self.script.threads.get_mut(t as usize) else {
            return false;
        };
        if step != NOWHERE {
            (thread.step, thread.arrived, thread.waits, thread.count) =
                (step, self.shared.now, NOBODY, 0);
            return true;
        }
        let ended = std::mem::replace(thread, IDLE);
        self.script.busy.give(t);
        let once = self.is_once(ended.start);
        if let Some(count) = self
            .script
            .of_start
            .get_mut(usize::from(ended.start))
            .filter(|_| !once)
        {
            *count = count.saturating_sub(1);
        }
        if let Some(body) = self.script.bodies.get_mut(ended.body as usize) {
            body.alive = body.alive.saturating_sub(1);
            if body.first == t {
                body.first = NOBODY;
            }
            if body.alive == 0 {
                self.script.wake = 0;
                if body.owner == NOBODY {
                    self.shared.replies.extend(body.reply.take());
                    self.script.rooms.give(ended.body);
                }
            }
        }
        false
    }

    /// Looks at the step a thread is at. None: the work or the time is used up. Then nothing has happened, and the step
    /// is looked at again next frame; so everything here asks first and acts after.
    fn look(&mut self, t: u32) -> Option<Look> {
        let p = self.program;
        let thread = self.script.threads.get(t as usize).copied()?;
        let step = p.steps.get(thread.step as usize)?;
        self.pay_for_step(step.id.as_ref(), step.name.as_ref())?;
        let exit = |k: usize| Look::Go(step.next.get(k).copied().unwrap_or(NOWHERE));
        let mut ended = None;
        if thread.waits != NOBODY {
            let body = self.script.bodies.get(thread.waits as usize)?;
            if body.alive > 0 {
                return Some(if body.first == NOBODY {
                    Look::Wait
                } else {
                    Look::Run(body.first)
                });
            }
            ended = Some(thread.waits);
        }
        self.look_from(t, thread.sender);
        let since = self.shared.now - thread.arrived;

        Some(match &step.what {
            Do::Branch(condition) => exit(usize::from(!self.value(*condition)?.flag())),
            Do::Set(variable, value) => {
                let value = self.value(*value)?;
                let text = self.script.text(value);
                self.script.assign(usize::from(*variable), value, text);
                exit(0)
            }
            Do::SetLanes(variable, lanes) => {
                let value = Value::Vector(self.vector(lanes)?);
                self.script
                    .assign(usize::from(*variable), value, Text::EMPTY);
                exit(0)
            }
            Do::SetElsewhere(address, value) => {
                let value = self.get(*value);
                self.assign_elsewhere(address, value)?;
                exit(0)
            }
            Do::SetLanesElsewhere(address, lanes) => {
                let value = Value::Vector(self.vector(lanes)?);
                self.assign_elsewhere(address, value)?;
                exit(0)
            }
            Do::Delay(time) => {
                let length = (f64::from(self.value(*time)?.real()) * 1e6) as i64;
                if since < length {
                    return Some(self.sleep(if self.steady(*time) {
                        thread.arrived.saturating_add(length)
                    } else {
                        0
                    }));
                }
                exit(0)
            }
            Do::RandomDelay(low, high) => {
                let mut ms = thread.count - 1;
                if ms < 0 {
                    let low = f64::from(self.get(*low).real());
                    let high = f64::from(self.value(*high)?.real());
                    let part = self.script.draw(1001) as f64 / 1000.0;
                    ms = ((low + (high - low).max(0.0) * part) * 1000.0).clamp(0.0, 2e9) as i32;
                    self.count(t, ms + 1);
                }
                let length = i64::from(ms) * 1000;
                if since < length {
                    return Some(self.sleep(thread.arrived.saturating_add(length)));
                }
                exit(0)
            }
            Do::NextFrame if since == 0 => self.sleep(0),
            Do::Until(condition) if !self.value(*condition)?.flag() => {
                self.sleep(if self.steady(*condition) { i64::MAX } else { 0 })
            }
            Do::WaitEvent { .. } if thread.count == 0 => self.sleep(i64::MAX),
            Do::NextFrame | Do::Until(_) | Do::WaitEvent { .. } => exit(0),
            // The condition is read before each round, one round a frame at most.
            Do::While(_) if ended.is_some() => {
                self.leave_body(t, ended);
                self.sleep(0)
            }
            Do::While(condition) => {
                if *condition != Arg::None && !self.value(*condition)?.flag() {
                    exit(1)
                } else {
                    self.begin(t, &thread, step.next.first(), 0, None)
                }
            }
            Do::For(count) | Do::Repeat(count) => {
                let rounds = if *count == Arg::None {
                    i32::MAX
                } else {
                    self.value(*count)?.int()
                };
                let mut round = thread.count;
                let one_a_frame = matches!(step.what, Do::Repeat(_));
                let body = step.next.first().filter(|s| **s != NOWHERE);
                if ended.is_some() || body.is_none() && one_a_frame && round < rounds {
                    self.leave_body(t, ended);
                    round = round.saturating_add(1);
                    self.count(t, round);
                    if one_a_frame {
                        return Some(self.sleep(0));
                    }
                }
                if round >= rounds || body.is_none() {
                    exit(1)
                } else {
                    self.begin(t, &thread, body, round, None)
                }
            }
            Do::Fork => {
                self.beside(&thread, step.next.get(1));
                exit(0)
            }
            Do::Join(count, counter) => {
                let count = self.value(*count)?.int();
                let arrived = self.counter(*counter);
                *arrived = arrived.saturating_add(1);
                if i64::from(*arrived) >= i64::from(count) {
                    *arrived = 0;
                    exit(0)
                } else {
                    exit(1)
                }
            }
            Do::Toggle(counter) => {
                let turn = self.counter(*counter);
                *turn ^= 1;
                exit(usize::from(*turn == 0))
            }
            Do::Shuffle(counter) => {
                let exits = step.next.len();
                let mut used = *self.counter(*counter);
                if used.count_ones() as usize >= exits {
                    used = 0;
                }
                let free = exits as u64 - u64::from(used.count_ones());
                let pick = self.script.draw(free) as usize;
                let k = (0..exits)
                    .filter(|k| used >> k & 1 == 0)
                    .nth(pick)
                    .unwrap_or(0);
                *self.counter(*counter) = used | 1 << k;
                exit(k)
            }
            Do::Chance => exit(self.script.draw(step.next.len() as u64) as usize),
            Do::Switch(value, cases) => {
                let symbol = self.value(*value)?.symbol();
                self.script.work += cases.len() as u32 / 8;
                let case = |wanted| cases.iter().find(|c| c.0 == wanted).map(|c| c.1);
                match case(symbol).or_else(|| case(u64::MAX)) {
                    Some(NOWHERE) => Look::Go(NOWHERE),
                    Some(k) => exit(k as usize),
                    None => exit(0),
                }
            }
            Do::Call {
                function,
                call,
                args,
            } => {
                if let Some(body) = ended {
                    self.keep_results(usize::from(*call), body);
                    self.leave_body(t, ended);
                    return Some(exit(0));
                }
                let params = self.params(*args)?;
                match p.functions.get(usize::from(*function)) {
                    Some(f) if f.step != NOWHERE => {
                        self.begin(t, &thread, Some(&f.step), 0, Some(params))
                    }
                    _ => exit(0),
                }
            }
            Do::Give(k, value) => {
                let value = self.value(*value)?;
                if let Some(scope) = self.scope() {
                    let value =
                        self.script
                            .keep(p, Keeper::Body(scope), usize::from(*k), value, |s| {
                                s.text(value)
                            });
                    let body = self.script.bodies.get_mut(scope as usize);
                    if let Some(place) = body.and_then(|b| b.params.get_mut(usize::from(*k))) {
                        *place = value;
                    }
                    self.script.wake = 0;
                }
                exit(0)
            }
            Do::CallElsewhere { to, wait, args } => match thread.count {
                0 => self.call_elsewhere(t, to, *wait, *args)?,
                1 => self.sleep(i64::MAX),
                _ => exit(0),
            },
            Do::Timeline(clips, end) => {
                for (start, clip) in clips.iter().skip(thread.count as usize) {
                    if *start > since {
                        return Some(self.sleep(thread.arrived.saturating_add(*start)));
                    }
                    self.pay_for_step(step.id.as_ref(), step.name.as_ref())?;
                    if *clip != NOWHERE && !self.beside(&thread, Some(clip)) {
                        return Some(self.sleep(0));
                    }
                    let begun = self.script.threads.get(t as usize)?.count;
                    self.count(t, begun + 1);
                }
                if since < *end {
                    self.sleep(thread.arrived.saturating_add(*end))
                } else {
                    exit(0)
                }
            }
            Do::SendHere {
                event,
                sender,
                component,
            } => {
                let or_nobody = |arg: Arg, value: Value| {
                    if arg == Arg::None {
                        Event::NOBODY
                    } else {
                        value.symbol()
                    }
                };
                let from = or_nobody(*sender, self.get(*sender));
                let module = or_nobody(*component, self.get(*component));
                let name = self.value(*event)?.symbol();
                self.deliver(Event {
                    name,
                    sender: from,
                    module,
                });
                exit(0)
            }
            Do::SendActor {
                event,
                to,
                component,
            } => {
                let to = self.get(*to).somebody().unwrap_or(self.script.actor);
                let component = self.get(*component).somebody();
                let name = self.value(*event)?.symbol();
                let event = Event {
                    name,
                    sender: self.script.actor,
                    module: self.script.module,
                };
                self.send(Sent {
                    event,
                    to: Some(to),
                    component,
                });
                exit(0)
            }
            Do::SendAll {
                event,
                sender,
                component,
            } => {
                let sender = self.get(*sender).somebody().unwrap_or(self.script.actor);
                let module = self
                    .get(*component)
                    .somebody()
                    .unwrap_or(self.script.module);
                let name = self.value(*event)?.symbol();
                self.send(Sent {
                    event: Event {
                        name,
                        sender,
                        module,
                    },
                    to: None,
                    component: None,
                });
                exit(0)
            }
            Do::Act {
                act,
                row,
                args,
                price,
            } => {
                let from = self.gather(*args);
                self.script.work = self.script.work.saturating_add(*price);
                if self.over() {
                    self.shared.inputs.truncate(from);
                    return None;
                }
                let result = act(
                    self.host,
                    &call(self.script, self.shared, *row, from, since, thread.sender),
                );
                self.shared.inputs.truncate(from);
                match result {
                    Act::Done => exit(0),
                    Act::Exit(k) => exit(usize::from(k)),
                    Act::Wait => self.sleep(0),
                    Act::Dropped => {
                        if !self.script.faulted_at(self.shared.now) {
                            self.script.fault(self.shared.now, self.limits);
                            self.note_fault("the server dropped", &step.id, &step.name);
                        }
                        exit(0)
                    }
                }
            }
            Do::Skip => exit(0),
            Do::End => Look::Go(NOWHERE),
        })
    }

    /// One unit for a step, and now and then a look at the host's clock.
    fn pay_for_step(&mut self, id: &str, name: &str) -> Option<()> {
        self.script.work += 1;
        self.look_at_clock();
        if self.over() {
            if !self.shared.late {
                self.note_fault("too much work in one frame", id, name);
            }
            return None;
        }
        Some(())
    }

    fn look_at_clock(&mut self) {
        self.shared.looks = self.shared.looks.wrapping_add(1);
        if self.shared.looks % 64 == 0 && self.host.out_of_time() {
            let late = if self.delivering {
                &mut self.shared.late_after
            } else {
                &mut self.shared.late
            };
            *late = true;
        }
    }

    /// Keeps the first reason only: a script is stopped after several, and the first says most.
    fn note_fault(&mut self, what: &str, id: &str, name: &str) {
        if self.script.fault_text.is_empty() {
            self.script.fault_text = format!(
                "script '{}': {what}, at step {id} ({name})",
                self.program.name()
            );
        }
    }

    fn sleep(&mut self, until: i64) -> Look {
        self.script.wake = self.script.wake.min(until);
        Look::Wait
    }

    fn steady(&self, arg: Arg) -> bool {
        match arg {
            Arg::Node(n) => self.program.nodes.get(n as usize).is_some_and(|n| n.steady),
            _ => true,
        }
    }

    fn count(&mut self, t: u32, count: i32) {
        if let Some(thread) = self.script.threads.get_mut(t as usize) {
            thread.count = count;
        }
    }

    fn counter(&mut self, k: u16) -> &mut u32 {
        // Every step that counts got a counter when the program was loaded; the other branch is never taken.
        match self.script.counters.get_mut(usize::from(k)) {
            Some(counter) => counter,
            None => &mut self.script.dropped,
        }
    }

    /// Begins a body that `t` waits for. Without a free thread, or too deep, it tries again next frame.
    fn begin(
        &mut self,
        t: u32,
        from: &Thread,
        step: Option<&u32>,
        round: i32,
        params: Option<[Value; PARAMS]>,
    ) -> Look {
        let step = step.copied().unwrap_or(NOWHERE);
        if step == NOWHERE || from.depth >= self.limits.nesting {
            return self.sleep(0);
        }
        let Some(b) = self.script.rooms.take() else {
            return self.sleep(0);
        };
        let thread = Thread {
            step,
            body: b,
            round,
            sender: from.sender,
            depth: from.depth + 1,
            nested: true,
            ..IDLE
        };
        let Some(first) = self.script.arm(self.shared.now, thread) else {
            self.script.rooms.give(b);
            return self.sleep(0);
        };
        let scope = if params.is_some() {
            b
        } else {
            self.scope().unwrap_or(NOBODY)
        };
        let mut params = params.unwrap_or([Value::None; PARAMS]);
        for (k, param) in params.iter_mut().enumerate() {
            let value = *param;
            *param = self
                .script
                .keep(self.program, Keeper::Body(b), k, value, |s| s.text(value));
        }
        if let Some(body) = self.script.bodies.get_mut(b as usize) {
            *body = Body {
                params,
                scope,
                alive: 1,
                first,
                owner: t,
                reply: None,
            };
        }
        if let Some(thread) = self.script.threads.get_mut(t as usize) {
            thread.waits = b;
        }
        Look::Run(first)
    }

    /// The body a thread waited for has ended; its room is free again.
    fn leave_body(&mut self, t: u32, body: Option<u32>) {
        if let (Some(body), Some(thread)) = (body, self.script.threads.get_mut(t as usize)) {
            thread.waits = NOBODY;
            self.script.rooms.give(body);
        }
    }

    /// Another thread beside this one, part of the same body, but not of a loop's round: as in the game, its loop number
    /// is 0. A start that counts for ever doesn't count it. False: no thread was free.
    fn beside(&mut self, from: &Thread, step: Option<&u32>) -> bool {
        let step = step.copied().unwrap_or(NOWHERE);
        let start = if self.is_once(from.start) {
            NO_START
        } else {
            from.start
        };
        let thread = Thread {
            step,
            waits: NOBODY,
            count: 0,
            round: 0,
            start,
            nested: false,
            ..*from
        };
        if self.script.arm(self.shared.now, thread).is_none() {
            return false;
        }
        if let Some(body) = self.script.bodies.get_mut(from.body as usize) {
            body.alive += 1;
        }
        true
    }

    /// The body that holds the inputs of the function the thread runs in.
    fn scope(&self) -> Option<u32> {
        let thread = self.script.threads.get(self.thread as usize)?;
        self.script
            .bodies
            .get(thread.body as usize)
            .map(|b| b.scope)
            .filter(|b| *b != NOBODY)
    }

    fn keep_results(&mut self, call: usize, body: u32) {
        let mut results = self
            .script
            .bodies
            .get(body as usize)
            .map_or([Value::None; PARAMS], |b| b.params);
        for (k, result) in results.iter_mut().enumerate() {
            let value = *result;
            *result = self
                .script
                .keep(self.program, Keeper::Call(call as u16), k, value, |s| {
                    s.text(value)
                });
        }
        if let Some(place) = self.script.results.get_mut(call) {
            *place = results;
            self.script.wake = 0;
        }
    }

    fn call_elsewhere(&mut self, t: u32, to: &Address, wait: Arg, args: Span) -> Option<Look> {
        let place = self.script.calls_out.len();
        if place >= CALLS_OUT {
            return Some(self.sleep(0));
        }
        let (actor, component) = (
            self.get(to.actor).somebody(),
            self.get(to.component).somebody(),
        );
        let function = self.get(to.hash).symbol();
        let wait = wait == Arg::None || self.get(wait).flag();
        let mut args = self.params(args)?;
        for (k, arg) in args.iter_mut().enumerate() {
            let value = *arg;
            *arg = self
                .script
                .keep(self.program, Keeper::CallOut(place), k, value, |s| {
                    s.text(value)
                });
        }
        let reply = wait.then_some(Reply {
            script: self.script.id,
            thread: t,
        });
        self.script.calls_out.push(CallOut {
            actor,
            component,
            function,
            args,
            reply,
        });
        self.count(t, if wait { 1 } else { 2 });
        Some(self.sleep(if wait { i64::MAX } else { 0 }))
    }

    /// Every script that listens costs the sender: 8 of them one unit.
    fn send(&mut self, sent: Sent) {
        let listeners = self
            .shared
            .listeners
            .get(&sent.event.name)
            .map_or(0, Vec::len);
        self.script.work = self.script.work.saturating_add(listeners as u32 / 8);
        if self.shared.sent.len() < MOST_SENT {
            self.shared.sent.push(sent);
        } else {
            self.script.dropped = self.script.dropped.saturating_add(1);
        }
    }

    /// The script and variable an address means. Of several on one object the one in the named script wins.
    fn find_elsewhere(&mut self, address: &Address) -> Option<(u32, u16)> {
        let actor = self
            .get(address.actor)
            .somebody()
            .unwrap_or(self.script.actor);
        let component = self.get(address.component).somebody();
        let hash = self.get(address.hash).symbol();
        let places = self
            .shared
            .variables
            .get(&(actor, hash))
            .map_or(&[][..], Vec::as_slice);
        self.script.work = self.script.work.saturating_add(places.len() as u32 / 8);
        let named = |s: u32| self.script_number(s).map(|s| s.module);
        let exact = component.and_then(|c| places.iter().find(|(s, _)| named(*s) == Some(c)));
        exact.or(places.first()).copied()
    }

    fn script_number(&self, id: u32) -> Option<&Script> {
        if id == self.script.id {
            return Some(self.script);
        }
        let after = (id as usize).checked_sub(self.before.len() + 1);
        self.before
            .get(id as usize)
            .or_else(|| self.after.get(after?))
    }

    fn assign_elsewhere(&mut self, address: &Address, value: Value) -> Option<()> {
        let place = self.find_elsewhere(address);
        if self.over() {
            return None;
        }
        let Some((script, variable)) = place else {
            return Some(());
        };
        let text = self.script.text(value);
        let after = (script as usize).checked_sub(self.before.len() + 1);
        let other = if script == self.script.id {
            Some(&mut *self.script)
        } else if let Some(k) = after {
            self.after.get_mut(k)
        } else {
            self.before.get_mut(script as usize)
        };
        if let Some(other) = other {
            other.assign(usize::from(variable), value, text);
        }
        Some(())
    }

    fn look_from(&mut self, thread: u32, sender: u64) {
        (self.thread, self.sender) = (thread, sender);
        self.shared.look = self.shared.look.wrapping_add(1);
        if self.shared.look == 0 {
            self.shared.known.fill((0, Value::None));
            self.shared.look = 1;
        }
    }

    /// An input of the step being looked at. None: the work was used up on the way.
    fn value(&mut self, arg: Arg) -> Option<Value> {
        let value = self.get(arg);
        (!self.over()).then_some(value)
    }

    fn vector(&mut self, lanes: &[Arg; 4]) -> Option<[f32; 4]> {
        let vector = lanes.map(|lane| self.get(lane).real());
        (!self.over()).then_some(vector)
    }

    fn params(&mut self, args: Span) -> Option<[Value; PARAMS]> {
        let mut params = [Value::None; PARAMS];
        for (param, arg) in params.iter_mut().zip(self.program.args(args)) {
            *param = self.get(*arg);
        }
        (!self.over()).then_some(params)
    }

    /// Works out inputs and leaves them at the end of `shared.inputs`. Returns where they begin.
    fn gather(&mut self, args: Span) -> usize {
        let from = self.shared.inputs.len();
        for arg in self.program.args(args) {
            let value = self.get(*arg);
            self.shared.inputs.push(value);
        }
        from
    }

    /// Once the work is used up this gives nothing at once; every caller looks at `over` before it acts on a value. It
    /// calls itself, at most `value_depth` deep, so it keeps nothing big on the stack.
    #[inline(always)]
    fn get(&mut self, arg: Arg) -> Value {
        match arg {
            Arg::None => Value::None,
            Arg::Literal(k) => self.program.literal(k),
            Arg::Node(n) => self.work_out(n as usize),
        }
    }

    fn work_out(&mut self, n: usize) -> Value {
        let p = self.program;
        let Some(priced) = p.nodes.get(n) else {
            return Value::None;
        };
        if priced.shared {
            if let Some((_, value)) = self
                .shared
                .known
                .get(n)
                .filter(|(look, _)| *look == self.shared.look)
            {
                return *value;
            }
        }
        if self.script.work > self.script.cap {
            return Value::None;
        }
        self.script.work = self.script.work.saturating_add(priced.price);
        let value = match &priced.node {
            Node::Variable(v) => return self.script.value(usize::from(*v)),
            Node::Known(value) => return *value,
            Node::Sender => return Value::Symbol(self.sender),
            Node::Param(k) => return self.param(usize::from(*k)),
            Node::Result { call, output } => {
                let results = self.script.results.get(usize::from(*call));
                return results
                    .and_then(|r| r.get(usize::from(*output)))
                    .copied()
                    .unwrap_or_default();
            }
            Node::Lane(of, k) => Value::Real(self.get(*of).lane(usize::from(*k))),
            Node::Sum(op, [a, b, c]) => {
                let (a, b) = (self.get(*a), self.get(*b));
                let c = self.get(*c);
                ops::sum(*op, a, b, c)
            }
            Node::Lazy(lazy, [a, b, c]) => {
                let first = self.get(*a);
                match lazy {
                    Lazy::And => Value::Flag(first.flag() && self.get(*b).flag()),
                    Lazy::Or => Value::Flag(first.flag() || self.get(*b).flag()),
                    Lazy::Select => self.get(if first.flag() { *b } else { *c }),
                    Lazy::Then => self.get(*b),
                }
            }
            Node::Own(own, [a, b, _]) => {
                let (a, b) = (self.get(*a), self.get(*b));
                self.own(*own, a, b)
            }
            Node::Letters(op, [a, b, c], place) => {
                let (a, b) = (self.get(*a), self.get(*b));
                let c = self.get(*c);
                self.letters(*op, [a, b, c], *place)
            }
            Node::Ask(ask, row, args) => {
                self.look_at_clock();
                let from = self.gather(*args);
                let value = if self.over() {
                    Value::None
                } else {
                    // A text of its own isn't something a host can have; it answers one with `ask_text`.
                    match ask(
                        self.host,
                        &call(
                            self.script,
                            self.shared,
                            *row,
                            from,
                            self.since(),
                            self.sender,
                        ),
                    ) {
                        Value::Text(_) => Value::None,
                        value => value,
                    }
                };
                self.shared.inputs.truncate(from);
                value
            }
            Node::AskText(ask, row, args, place) => {
                self.look_at_clock();
                let from = self.gather(*args);
                if !self.over() {
                    let text = ask(
                        self.host,
                        &call(
                            self.script,
                            self.shared,
                            *row,
                            from,
                            self.since(),
                            self.sender,
                        ),
                    );
                    self.script.put_text(*place, text);
                }
                self.shared.inputs.truncate(from);
                Value::Text(*place)
            }
            Node::Elsewhere(address, lane, place) => self.elsewhere(address, *lane, *place),
        };
        if priced.shared {
            if let Some(known) = self.shared.known.get_mut(n) {
                *known = (self.shared.look, value);
            }
        }
        value
    }

    fn since(&self) -> i64 {
        let thread = self.script.threads.get(self.thread as usize);
        thread.map_or(0, |t| self.shared.now - t.arrived)
    }

    fn param(&self, k: usize) -> Value {
        let body = self
            .scope()
            .and_then(|b| self.script.bodies.get(b as usize));
        body.and_then(|b| b.params.get(k))
            .copied()
            .unwrap_or_default()
    }

    fn own(&mut self, own: Own, low: Value, high: Value) -> Value {
        let seconds = |us: i64| Value::Real(us as f32 / 1_000_000.0);
        let now = self.shared.now;
        let thread = self.script.threads.get(self.thread as usize).copied();
        let thread = thread.unwrap_or(Thread {
            arrived: now,
            spawned: now,
            ..IDLE
        });
        match own {
            Own::GameTime => seconds(now),
            Own::FrameTime => seconds(self.shared.delta),
            Own::SinceSpawn => seconds(now - thread.spawned),
            Own::SinceArrival => seconds(now - thread.arrived),
            Own::Seed => Value::Int(self.script.seed as i32),
            Own::ArrivalLow => Value::Int(thread.arrived as i32),
            Own::Round => Value::Int(thread.round),
            Own::Random => {
                let (low, high) = (i64::from(low.int()), i64::from(high.int()));
                let step = if high < low {
                    0
                } else {
                    self.script.draw((high - low) as u64 + 1)
                };
                Value::Int((low + step as i64) as i32)
            }
        }
    }

    #[inline(never)]
    fn letters(&mut self, op: Letters, inputs: [Value; 3], place: TextId) -> Value {
        let [a, b, _] = inputs;
        let mut out = Text::EMPTY;
        let answer = ops::letters(
            op,
            inputs,
            &self.script.text(a),
            &self.script.text(b),
            &mut out,
        );
        answer.unwrap_or_else(|| {
            self.script.put_text(place, out);
            Value::Text(place)
        })
    }

    #[inline(never)]
    fn elsewhere(&mut self, address: &Address, lane: Option<u8>, place: TextId) -> Value {
        let Some((script, variable)) = self.find_elsewhere(address) else {
            return Value::None;
        };
        let Some(other) = self.script_number(script) else {
            return Value::None;
        };
        let value = other.value(usize::from(variable));
        match (value, lane) {
            (Value::Text(_), _) => {
                let text = other.text(value);
                self.script.put_text(place, text);
                if place.0 == u32::MAX {
                    Value::None
                } else {
                    Value::Text(place)
                }
            }
            (value, Some(k)) => Value::Real(value.lane(usize::from(k))),
            (value, None) => value,
        }
    }
}

fn call<'a>(
    script: &'a Script,
    shared: &'a Shared,
    row: u16,
    from: usize,
    since: i64,
    sender: u64,
) -> Call<'a> {
    Call {
        step: usize::from(row),
        script: script.id as usize,
        actor: script.actor,
        module: script.module,
        sender,
        now_us: shared.now,
        in_step_us: since,
        inputs: shared.inputs.get(from..).unwrap_or(&[]),
        texts: &script.texts,
    }
}

impl Kind {
    /// Whether a start value has this kind of variable's type.
    pub fn takes(self, value: Value) -> bool {
        matches!(
            (self, value),
            (Kind::Int, Value::Int(_))
                | (Kind::Real, Value::Real(_) | Value::Int(_))
                | (Kind::Flag, Value::Flag(_))
                | (Kind::Symbol, Value::Symbol(_))
                | (Kind::Vector, Value::Vector(_))
        )
    }
}
