//! All scripts of one match.

use std::collections::HashMap;
use std::sync::Arc;

use crate::host::{Event, Host};
use crate::limits::Limits;
use crate::program::{Kind, PARAMS, Problem, ProblemKind, Program};
use crate::run::{CallOut, Frame, Script, Sent, Shared};
use crate::value::{Text, Value};

/// A script on an object: one row of `scripts.run` in the map file.
pub struct Row<H> {
    program: Arc<Program<H>>,
    actor: u64,
    module: u64,
    optional: bool,
    values: Vec<(usize, Value, Text)>,
}

impl<H> Row<H> {
    /// `actor` is the object it sits on, `module` the script's own hash.
    pub fn new(program: Arc<Program<H>>, actor: u64, module: u64) -> Row<H> {
        Row {
            program,
            actor,
            module,
            optional: false,
            values: Vec::new(),
        }
    }

    /// The map can do without it: if it gets stopped, the match goes on.
    pub fn optional(mut self) -> Row<H> {
        self.optional = true;
        self
    }

    /// A start value for this object alone.
    pub fn set(&mut self, variable: &str, value: Value) -> Result<(), Problem> {
        let k = self.find(variable, |kind| kind.takes(value))?;
        self.values.push((k, value, Text::EMPTY));
        Ok(())
    }

    /// The same for a variable that holds a text.
    pub fn set_text(&mut self, variable: &str, text: &str) -> Result<(), Problem> {
        let k = self.find(variable, |kind| matches!(kind, Kind::Text(_)))?;
        self.values.push((k, Value::None, Text::new(text)));
        Ok(())
    }

    fn find(&self, variable: &str, fits: impl Fn(Kind) -> bool) -> Result<usize, Problem> {
        let mut variables = self.program.variables.iter();
        variables
            .position(|v| *v.name == *variable && fits(v.kind))
            .ok_or_else(|| Problem {
                kind: ProblemKind::BadScript,
                text: format!(
                    "script '{}' has no variable '{variable}' that takes this",
                    self.program.name()
                ),
            })
    }
}

/// Why a match ends without a winner. The numbers count the rows given to [`Map::new`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// This script did too much again and again; [`Map::fault`] says where.
    Script(usize),
    /// The longest match is over.
    TooLong,
    /// The scripts kept running out of the server's time. This one did most.
    TooSlow(usize),
}

/// All scripts of one match while it runs.
pub struct Map<H> {
    programs: Vec<Arc<Program<H>>>,
    scripts: Vec<Script>,
    shared: Shared,
    /// Which script on an object has a function, by the function's hash.
    functions: HashMap<(u64, u64), Vec<(u32, u32)>>,
    /// The first script with a function, for calls that name no object.
    any_function: HashMap<u64, (u32, u32)>,
    limits: Limits,
    began: Option<i64>,
    late: u32,
    work: u32,
    /// Nobody but the scripts ends the match, so the longest match counts.
    pub owns_the_end: bool,
}

impl<H: Host> Map<H> {
    /// Reserves everything the scripts need. They start in the first frame. Log the seed: with it and the same events
    /// everything happens again.
    pub fn new(rows: Vec<Row<H>>, seed: u64, limits: Limits) -> Result<Map<H>, Problem> {
        let most_values = rows
            .iter()
            .map(|r| r.program.nodes.len())
            .max()
            .unwrap_or(0);
        let bytes = rows
            .iter()
            .map(|r| r.program.running_bytes(&limits))
            .sum::<usize>()
            + Shared::bytes(most_values);
        if rows.len() > limits.scripts || bytes > limits.map_bytes {
            let text = format!(
                "{} scripts that need {bytes} bytes while running",
                rows.len()
            );
            return Err(Problem {
                kind: ProblemKind::TooBig,
                text,
            });
        }
        let mut map = Map {
            programs: Vec::with_capacity(rows.len()),
            scripts: Vec::with_capacity(rows.len()),
            shared: Shared::new(most_values),
            functions: HashMap::new(),
            any_function: HashMap::new(),
            limits,
            began: None,
            late: 0,
            work: 0,
            owns_the_end: true,
        };
        for (row, id) in rows.into_iter().zip(0u32..) {
            // Seeds in a row would make the first random numbers look alike.
            let own_seed = seed
                .wrapping_add(u64::from(id))
                .wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut script = Script::new(&row.program, id, own_seed);
            (script.actor, script.module, script.optional) = (row.actor, row.module, row.optional);
            for (variable, value, text) in row.values {
                script.assign(variable, value, text);
            }
            map.add(script, row.program);
        }
        Ok(map)
    }

    fn add(&mut self, script: Script, program: Arc<Program<H>>) {
        for event in program.listeners.keys() {
            self.shared
                .listeners
                .entry(*event)
                .or_default()
                .push(script.id);
        }
        for (variable, k) in program
            .variables
            .iter()
            .zip(0u16..)
            .filter(|(v, _)| v.hash != 0)
        {
            self.shared
                .variables
                .entry((script.actor, variable.hash))
                .or_default()
                .push((script.id, k));
        }
        for (function, k) in program.functions.iter().zip(0u32..) {
            for hash in function.hashes.into_iter().filter(|h| *h != 0) {
                self.functions
                    .entry((script.actor, hash))
                    .or_default()
                    .push((script.id, k));
                self.any_function.entry(hash).or_insert((script.id, k));
            }
        }
        self.scripts.push(script);
        self.programs.push(program);
    }

    /// Something happened on the server. The scripts hear it in the next frame.
    pub fn event(&mut self, event: Event) {
        let limits = &self.limits;
        for id in self.shared.listeners.get(&event.name).into_iter().flatten() {
            if let Some(script) = self.scripts.get_mut(*id as usize) {
                script.event(event, limits);
            }
        }
    }

    /// The same for an event a player's game sent. These are handed out first, from work of their own, so that players
    /// can't use up a script's work by sending much.
    pub fn player_event(&mut self, event: Event) {
        let limits = &self.limits;
        for id in self.shared.listeners.get(&event.name).into_iter().flatten() {
            if let Some(script) = self.scripts.get_mut(*id as usize) {
                script.player_event(event, limits);
            }
        }
    }

    /// Runs all scripts once. `now_us` counts microseconds from the start of the session. Some: the match is over
    /// without a winner.
    pub fn frame(&mut self, now_us: i64, host: &mut H) -> Option<End> {
        let now = now_us.max(self.shared.now);
        self.shared.delta = now - self.shared.now;
        self.shared.now = now;
        self.shared.late = false;
        self.work = 0;
        let began = *self.began.get_or_insert(now);

        let busiest = self.run_scripts(host);
        self.late = if self.shared.late {
            self.late + 1
        } else {
            self.late.saturating_sub(1)
        };
        if self.late >= self.limits.late_frames {
            return Some(End::TooSlow(busiest));
        }
        if self.work >= self.limits.map_work {
            if let Some(script) = self
                .scripts
                .get_mut(busiest)
                .filter(|s| !s.stopped && !s.faulted_at(now))
            {
                script.fault(now, &self.limits);
                if script.fault_text.is_empty() {
                    script.fault_text =
                        "the scripts of the map did too much together, this one most".to_string();
                }
            }
        }
        self.deliver_calls();
        for script in self.scripts.iter_mut().filter(|s| s.stopped) {
            script.let_go(&mut self.shared.replies);
        }
        for reply in std::mem::take(&mut self.shared.replies) {
            if let Some(script) = self.scripts.get_mut(reply.script as usize) {
                script.answered(reply);
            }
        }
        for sent in std::mem::take(&mut self.shared.sent) {
            host.sent(&sent.event, sent.to);
            self.deliver_event(&sent);
        }
        if let Some(script) = self.scripts.iter().find(|s| s.stopped && !s.optional) {
            return Some(End::Script(script.id as usize));
        }
        (self.owns_the_end && now - began >= self.limits.longest_match_us).then_some(End::TooLong)
    }

    /// Runs the scripts in their order until the map's work or the host's time is used up; the others wait for the next
    /// frame, with their events. Gives the one that did most.
    fn run_scripts(&mut self, host: &mut H) -> usize {
        let (mut busiest, mut most) = (0, 0);
        for (k, program) in self.programs.iter().enumerate() {
            if self.work >= self.limits.map_work || self.shared.late {
                break;
            }
            let Some((before, [script, after @ ..])) = self.scripts.split_at_mut_checked(k) else {
                break;
            };
            if !script.has_work(self.shared.now) {
                continue;
            }
            let frame = Frame {
                script,
                before,
                after,
                shared: &mut self.shared,
                program,
                host,
                limits: &self.limits,
                thread: u32::MAX,
                sender: Event::NOBODY,
                delivering: false,
            };
            let work = frame.run(self.limits.map_work - self.work);
            self.work = self.work.saturating_add(work);
            if work > most {
                (busiest, most) = (k, work);
            }
        }
        busiest
    }

    fn deliver_calls(&mut self) {
        for from in 0..self.scripts.len() {
            let Some(caller) = self
                .scripts
                .get_mut(from)
                .filter(|s| !s.calls_out.is_empty())
            else {
                continue;
            };
            let mut calls = std::mem::take(&mut caller.calls_out);
            for call in calls.drain(..) {
                if !self.deliver_call(from, &call) {
                    // Nobody has the function, or no thread was free for it: the caller goes on.
                    self.shared.replies.extend(call.reply);
                }
            }
            if let Some(caller) = self.scripts.get_mut(from) {
                caller.calls_out = calls;
            }
        }
    }

    fn deliver_call(&mut self, from: usize, call: &CallOut) -> bool {
        let Some(caller) = self.scripts.get(from) else {
            return false;
        };
        let texts: [Text; PARAMS] = call.args.map(|arg| caller.text(arg));
        let on = |actor: u64| {
            let places = self
                .functions
                .get(&(actor, call.function))
                .map_or(&[][..], Vec::as_slice);
            let module = |id: u32| self.scripts.get(id as usize).map(|s| s.module);
            let exact = call
                .component
                .and_then(|c| places.iter().find(|(id, _)| module(*id) == Some(c)));
            exact.or(places.first()).copied()
        };
        let place = match call.actor {
            Some(actor) => on(actor),
            None => on(caller.actor).or_else(|| self.any_function.get(&call.function).copied()),
        };
        let Some((id, function)) = place else {
            return false;
        };
        let (Some(script), Some(program)) = (
            self.scripts.get_mut(id as usize),
            self.programs.get(id as usize),
        ) else {
            return false;
        };
        let step = program.functions.get(function as usize).map(|f| f.step);
        step.is_some_and(|step| script.called(program, self.shared.now, step, call, &texts))
    }

    fn deliver_event(&mut self, sent: &Sent) {
        let limits = &self.limits;
        for id in self
            .shared
            .listeners
            .get(&sent.event.name)
            .into_iter()
            .flatten()
        {
            let script = self.scripts.get_mut(*id as usize);
            let meant = script.filter(|s| {
                sent.to.is_none_or(|actor| actor == s.actor)
                    && sent.component.is_none_or(|module| module == s.module)
            });
            if let Some(script) = meant {
                script.event(sent.event, limits);
            }
        }
    }

    /// Work all scripts did in the last frame.
    pub fn work(&self) -> u32 {
        self.work
    }

    /// The first time a script did too much: which step it was at.
    pub fn fault(&self, script: usize) -> Option<&str> {
        self.scripts
            .get(script)
            .map(|s| s.fault_text.as_str())
            .filter(|t| !t.is_empty())
    }

    /// Events nobody got because too many came at once.
    pub fn dropped_events(&self) -> u64 {
        self.scripts.iter().map(|s| u64::from(s.dropped)).sum()
    }

    /// A script's variable as it is now, for a log or a test. A text comes with [`Map::text`].
    pub fn variable(&self, script: usize, name: &str) -> Value {
        self.find_variable(script, name)
            .map_or(Value::None, |(s, k)| s.value(k))
    }

    pub fn text(&self, script: usize, name: &str) -> Text {
        self.find_variable(script, name)
            .map_or(Text::EMPTY, |(s, k)| s.text(s.value(k)))
    }

    fn find_variable(&self, script: usize, name: &str) -> Option<(&Script, usize)> {
        let k = self
            .programs
            .get(script)?
            .variables
            .iter()
            .position(|v| *v.name == *name)?;
        Some((self.scripts.get(script)?, k))
    }
}
