//! Reads a program and checks all of it, so that the running half meets nothing it can't handle.

use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::host::{ActFn, AskFn, AskTextFn, Does, Host};
use crate::json::{self, Broken, Json};
use crate::limits::Limits;
use crate::ops::{self, Lazy, Letters, Op, Own, Sum};
use crate::value::{Text, TextId, Value};

/// Inputs and outputs a function can have.
pub(crate) const PARAMS: usize = 12;
/// Calls to other scripts one script can have under way at the end of a frame.
pub(crate) const CALLS_OUT: usize = 16;
/// "The thread ends", as a step to go to.
pub(crate) const NOWHERE: u32 = u32::MAX;

const MOST_INPUTS: usize = 64;
const MOST_EXITS: usize = 256;
const MOST_PROBLEMS: usize = 20;
const MOST_MISSING: usize = 1000;
const HOUR_MS: i64 = 3_600_000;
const LANES: [&str; 4] = ["x", "y", "z", "w"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProblemKind {
    /// Over one of the limits.
    TooBig,
    NotJson,
    /// It asks for steps this server doesn't have.
    NeedsStep,
    /// Broken inside: a jump to nowhere, an unknown operator, a wrong input.
    BadScript,
}

/// Why a program was refused.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub kind: ProblemKind,
    /// One sentence that names the script and the step.
    pub text: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let code = match self.kind {
            ProblemKind::TooBig => "too_big",
            ProblemKind::NotJson => "not_json",
            ProblemKind::NeedsStep => "needs_step",
            ProblemKind::BadScript => "bad_script",
        };
        write!(f, "{code}: {}", self.text)
    }
}

impl std::error::Error for Problem {}

/// An input of a step or an operator.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Arg {
    None,
    Literal(u32),
    Node(u32),
}

/// A row of inputs in `Program::args`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Span {
    from: u32,
    count: u32,
}

/// Something a script can work out.
pub(crate) enum Node<H> {
    Known(Value),
    Variable(u16),
    Param(u8),
    Result {
        call: u16,
        output: u8,
    },
    Lane(Arg, u8),
    Sum(Sum, [Arg; 3]),
    Lazy(Lazy, [Arg; 3]),
    Own(Own, [Arg; 3]),
    Letters(Letters, [Arg; 3], TextId),
    Sender,
    Ask(AskFn<H>, u16, Span),
    AskText(AskTextFn<H>, u16, Span, TextId),
    /// A variable of another script.
    Elsewhere(Address, Option<u8>, TextId),
}

/// Something of another script: on which object, in which of its scripts, by which hash.
#[derive(Clone, Copy)]
pub(crate) struct Address {
    pub actor: Arg,
    pub component: Arg,
    pub hash: Arg,
}

pub(crate) struct Priced<H> {
    pub node: Node<H>,
    pub price: u32,
    /// Changes only when the script itself changes something: nobody has to look again before that.
    pub steady: bool,
    /// Used in more than one place, so one look may need it twice.
    pub shared: bool,
}

pub(crate) enum Do<H> {
    Branch(Arg),
    Set(u16, Arg),
    SetLanes(u16, [Arg; 4]),
    SetElsewhere(Address, Arg),
    SetLanesElsewhere(Address, [Arg; 4]),
    Delay(Arg),
    RandomDelay(Arg, Arg),
    NextFrame,
    Until(Arg),
    WaitEvent {
        event: u64,
        actor: Arg,
    },
    While(Arg),
    Repeat(Arg),
    For(Arg),
    Fork,
    Join(Arg, u16),
    Toggle(u16),
    Shuffle(u16),
    Chance,
    Switch(Arg, Box<[(u64, u32)]>),
    Call {
        function: u16,
        call: u16,
        args: Span,
    },
    CallElsewhere {
        to: Address,
        wait: Arg,
        args: Span,
    },
    Give(u8, Arg),
    /// Start and step of each clip, by start, and the end of the last one. Microseconds.
    Timeline(Box<[(i64, u32)]>, i64),
    SendHere {
        event: Arg,
        sender: Arg,
        component: Arg,
    },
    SendActor {
        event: Arg,
        to: Arg,
        component: Arg,
    },
    SendAll {
        event: Arg,
        sender: Arg,
        component: Arg,
    },
    End,
    Act {
        act: ActFn<H>,
        row: u16,
        args: Span,
        price: u32,
    },
    /// A step the server lacks, in a program loaded with `allow_missing_steps`.
    Skip,
}

pub(crate) struct Step<H> {
    pub what: Do<H>,
    pub next: Box<[u32]>,
    pub id: Box<str>,
    pub name: Box<str>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum On {
    Init,
    Start,
    Event(u64),
}

pub(crate) struct Start {
    pub on: On,
    pub step: u32,
    pub actor: Arg,
    pub component: Arg,
    pub gate: Arg,
    /// So many of its threads at once.
    pub limit: u32,
    /// `limit` counts every thread this start ever began.
    pub once: bool,
}

/// What a script does about one event.
#[derive(Default)]
pub(crate) struct Listener {
    pub starts: Vec<u16>,
    /// A `WaitForEvent` waits for it.
    pub waits: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    Int,
    Real,
    Flag,
    Symbol,
    Text(TextId),
    Vector,
}

pub(crate) struct Variable {
    pub name: Box<str>,
    pub hash: u64,
    pub kind: Kind,
}

pub(crate) struct Function {
    pub hashes: [u64; 2],
    pub step: u32,
}

/// A script, read and checked. Every object that carries it shares one; see [`Map`](crate::Map) for running it.
pub struct Program<H> {
    pub(crate) name: Box<str>,
    pub(crate) threads: usize,
    pub(crate) variables: Box<[Variable]>,
    /// The variables' start values.
    pub(crate) values: Box<[Value]>,
    pub(crate) starts: Box<[Start]>,
    pub(crate) listeners: HashMap<u64, Listener>,
    pub(crate) functions: Box<[Function]>,
    pub(crate) steps: Box<[Step<H>]>,
    pub(crate) nodes: Box<[Priced<H>]>,
    literals: Box<[Value]>,
    args: Box<[Arg]>,
    pub(crate) counters: usize,
    pub(crate) calls: usize,
    pub(crate) calls_out: usize,
    /// The texts of literals and variables, with room for those of operators and answers.
    pub(crate) texts: Box<[Text]>,
    /// Which of a function's inputs and outputs can be a text, and which place among those it has.
    text_params: [Option<u8>; PARAMS],
    missing: Vec<String>,
}

/// Whose inputs or outputs a text is kept for.
#[derive(Clone, Copy)]
pub(crate) enum Keeper {
    Body(u32),
    Call(u16),
    CallOut(usize),
}

impl<H: Host> Program<H> {
    /// Reads a program, written as in FORMAT.md. On refusal, everything that is wrong with it: at most 20 problems, but all
    /// the steps this server lacks.
    pub fn load(text: &str, limits: &Limits) -> Result<Program<H>, Vec<Problem>> {
        let refuse = |kind, text: String| Err(vec![Problem { kind, text }]);
        if text.len() > limits.program_bytes {
            return refuse(
                ProblemKind::TooBig,
                format!("a program of {} bytes", text.len()),
            );
        }
        let json = match json::parse(text) {
            Ok(json) => json,
            Err(Broken::TooBig(what)) => {
                return refuse(
                    ProblemKind::TooBig,
                    format!("a program with too much {what}"),
                );
            }
            Err(Broken::At(at, why)) => {
                return refuse(ProblemKind::NotJson, format!("at byte {at}: {why}"));
            }
        };
        Loader::new(&json, limits).program()
    }
}

impl<H> Program<H> {
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The steps and questions the server lacks and where they are, the first 1,000. Empty unless the program was loaded
    /// with `allow_missing_steps`.
    pub fn missing_steps(&self) -> &[String] {
        &self.missing
    }

    /// Under how many names events and other scripts find a running copy.
    pub(crate) fn names(&self) -> usize {
        let functions = self
            .functions
            .iter()
            .flat_map(|f| f.hashes)
            .filter(|h| *h != 0)
            .count();
        // A function is listed twice: for its object, and for calls that name none.
        self.listeners.len() + self.variables.iter().filter(|v| v.hash != 0).count() + 2 * functions
    }

    /// Everything one running copy holds.
    pub fn running_bytes(&self, limits: &Limits) -> usize {
        crate::run::Script::bytes(self, limits)
    }

    pub(crate) fn literal(&self, k: u32) -> Value {
        self.literals.get(k as usize).copied().unwrap_or_default()
    }

    pub(crate) fn args(&self, span: Span) -> &[Arg] {
        let from = span.from as usize;
        self.args
            .get(from..from + span.count as usize)
            .unwrap_or(&[])
    }

    /// Where a text passed as parameter `k` is kept.
    pub(crate) fn text_place(&self, keeper: Keeper, k: usize) -> Option<TextId> {
        let lane = usize::from((*self.text_params.get(k)?)?);
        let row = match keeper {
            Keeper::Body(b) => b as usize,
            Keeper::Call(c) => self.threads + usize::from(c),
            Keeper::CallOut(n) => self.threads + self.calls + n,
        };
        Some(TextId(
            (self.texts.len() + row * self.text_lanes() + lane) as u32,
        ))
    }

    fn text_lanes(&self) -> usize {
        self.text_params.iter().flatten().count()
    }

    pub(crate) fn texts_running(&self) -> usize {
        self.texts.len() + (self.threads + self.calls + self.calls_out) * self.text_lanes()
    }
}

struct Loader<'a, H> {
    json: &'a Json<'a>,
    limits: &'a Limits,
    name: String,
    host: HashMap<(&'static str, &'static str), usize>,
    /// How many there are. Looking the list up for each step would let a file with many keys take seconds.
    steps: usize,
    problems: Vec<Problem>,
    missing: Vec<String>,
    literals: Vec<Value>,
    texts: Vec<Text>,
    args: Vec<Arg>,
    nodes: Vec<Priced<H>>,
    /// Nodes something uses already.
    used: HashSet<usize>,
    depths: Vec<u16>,
    /// The call step with this id, by its number among the calls.
    call_ids: HashMap<&'a str, u16>,
    counters: u16,
    calls: u16,
}

type Inputs<'a> = Option<&'a Json<'a>>;

/// Names from a file go into the host's log: short, and without control characters.
fn plain(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(64).collect()
}

fn text_or(json: &Json, key: &str, other: &str) -> String {
    json.get(key)
        .and_then(Json::text)
        .map_or(other.to_string(), plain)
}

fn index(json: Option<&Json>, below: usize) -> Option<usize> {
    json.and_then(Json::whole)
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n < below)
}

impl<'a, H: Host> Loader<'a, H> {
    fn new(json: &'a Json<'a>, limits: &'a Limits) -> Self {
        let host = H::steps()
            .iter()
            .enumerate()
            .map(|(k, s)| ((s.name, s.output), k))
            .collect();
        Loader {
            json,
            limits,
            name: text_or(json, "name", "?"),
            host,
            steps: json.get("steps").map_or(0, |s| s.list().len()),
            problems: Vec::new(),
            missing: Vec::new(),
            literals: Vec::new(),
            texts: Vec::new(),
            args: Vec::new(),
            nodes: Vec::new(),
            used: HashSet::new(),
            depths: Vec::new(),
            call_ids: HashMap::new(),
            counters: 0,
            calls: 0,
        }
    }

    fn list(&self, key: &str) -> &'a [Json<'a>] {
        self.json.get(key).map_or(&[], Json::list)
    }

    fn problem(&mut self, kind: ProblemKind, what: impl fmt::Display) {
        if self.problems.len() < MOST_PROBLEMS {
            self.problems.push(Problem {
                kind,
                text: format!("script '{}': {what}", self.name),
            });
        }
    }

    fn bad(&mut self, what: impl fmt::Display) {
        self.problem(ProblemKind::BadScript, what);
    }

    /// A list or a row of inputs that is something else. Read as empty, it would leave out a part without a word.
    fn wrong_shape(&self) -> Option<String> {
        let wrong = |json: &Json, lists: &[&'static str], object: &'static str| {
            let no_list = lists
                .iter()
                .find(|k| !matches!(json.get(k), None | Some(Json::List(_))));
            let no_object = !matches!(json.get(object), None | Some(Json::Object(_)));
            no_list.copied().or(no_object.then_some(object))
        };
        if let Some(key) = wrong(
            self.json,
            &["vars", "starts", "functions", "steps", "values"],
            "",
        ) {
            return Some(format!("'{key}' isn't a list"));
        }
        for (what, lists) in [
            ("steps", &["next", "cases", "clips"][..]),
            ("functions", &["params"]),
            ("vars", &["starts"]),
        ] {
            for (k, row) in self.list(what).iter().enumerate() {
                if !matches!(row, Json::Object(_)) {
                    return Some(format!("row {k} of '{what}' isn't an object"));
                }
                if let Some(key) = wrong(row, lists, "in") {
                    return Some(format!("'{key}' in row {k} of '{what}' has the wrong type"));
                }
            }
        }
        let inputs = |v: &'a Json<'a>| {
            v.at(if v.at(0).and_then(Json::text) == Some("ask") {
                3
            } else {
                2
            })
        };
        let has_inputs = |v: &Json| matches!(v.at(0).and_then(Json::text), Some("ask" | "op"));
        let mut values = self.list("values").iter();
        let bad = values
            .position(|v| has_inputs(v) && !matches!(inputs(v), None | Some(Json::Object(_))))?;
        Some(format!("the inputs of value {bad} aren't an object"))
    }

    fn program(mut self) -> Result<Program<H>, Vec<Problem>> {
        if self.json.get("program").and_then(Json::whole) != Some(1) {
            self.bad("isn't a program of version 1");
            return Err(self.problems);
        }
        if let Some(what) = self.wrong_shape() {
            self.bad(what);
            return Err(self.problems);
        }
        let threads = match self.json.get("threads") {
            None => 8,
            Some(n) => index(Some(n), usize::MAX).unwrap_or(0),
        };
        let sizes = [
            ("steps", self.list("steps").len(), 0, self.limits.steps),
            ("values", self.list("values").len(), 0, self.limits.values),
            ("variables", self.list("vars").len(), 0, 4096),
            ("starts", self.list("starts").len(), 0, 1024),
            ("functions", self.list("functions").len(), 0, 1024),
            ("threads", threads, 1, self.limits.threads),
        ];
        for (what, n, least, most) in sizes {
            if n < least || n > most.min(usize::from(u16::MAX)) {
                self.problem(
                    ProblemKind::TooBig,
                    format_args!("{n} {what}, {least} to {most} are allowed"),
                );
            }
        }
        if !self.problems.is_empty() {
            return Err(self.problems);
        }

        let (variables, values) = self.variables();
        self.find_calls();
        for (k, json) in self.list("values").iter().enumerate() {
            self.node(k, json, &variables);
        }
        let functions = self.functions();
        let steps: Vec<Step<H>> = self
            .list("steps")
            .iter()
            .filter_map(|s| self.step(s, &variables, functions.len()))
            .collect();
        let starts = self.starts();
        if !self.missing.is_empty() && !self.limits.allow_missing_steps {
            let text = format!(
                "script '{}' needs what this server lacks: {}",
                self.name,
                self.missing.join("; ")
            );
            self.problems.insert(
                0,
                Problem {
                    kind: ProblemKind::NeedsStep,
                    text,
                },
            );
        }
        if !self.problems.is_empty() {
            return Err(self.problems);
        }

        let mut listeners: HashMap<u64, Listener> = HashMap::new();
        for (k, start) in starts.iter().enumerate() {
            if let On::Event(event) = start.on {
                listeners.entry(event).or_default().starts.push(k as u16);
            }
        }
        for step in &steps {
            if let Do::WaitEvent { event, .. } = step.what {
                listeners.entry(event).or_default().waits = true;
            }
        }
        let calls_out = steps
            .iter()
            .any(|s| matches!(s.what, Do::CallElsewhere { .. }));
        let program = Program {
            text_params: self.text_params(&steps, &variables),
            name: self.name.as_str().into(),
            threads,
            variables: variables.into(),
            values: values.into(),
            starts: starts.into(),
            listeners,
            functions: functions.into(),
            steps: steps.into(),
            nodes: self.nodes.into(),
            literals: self.literals.into(),
            args: self.args.into(),
            counters: usize::from(self.counters),
            calls: usize::from(self.calls),
            calls_out: if calls_out { CALLS_OUT } else { 0 },
            texts: self.texts.into(),
            missing: self.missing,
        };
        let bytes = program.running_bytes(self.limits);
        if bytes > self.limits.script_bytes {
            let text = format!(
                "script '{}' needs {bytes} bytes while running, {} are allowed",
                program.name, self.limits.script_bytes
            );
            return Err(vec![Problem {
                kind: ProblemKind::TooBig,
                text,
            }]);
        }
        Ok(program)
    }

    fn new_text(&mut self, text: Text) -> TextId {
        self.texts.push(text);
        TextId(self.texts.len() as u32 - 1)
    }

    fn literal(&mut self, value: Value) -> Arg {
        self.literals.push(value);
        Arg::Literal(self.literals.len() as u32 - 1)
    }

    fn span(&mut self, args: impl IntoIterator<Item = Arg>) -> Span {
        let from = self.args.len();
        self.args.extend(args);
        Span {
            from: from as u32,
            count: (self.args.len() - from) as u32,
        }
    }

    fn variables(&mut self) -> (Vec<Variable>, Vec<Value>) {
        let mut variables = Vec::new();
        let mut values = Vec::new();
        for v in self.list("vars") {
            let name = text_or(v, "name", "?");
            let bits = |j: &Json| j.hash();
            let start = v.get("start");
            let (kind, value) = match v.get("type").and_then(Json::text).unwrap_or("") {
                "string" => {
                    let id = self.new_text(Text::new(start.and_then(Json::text).unwrap_or("")));
                    (Kind::Text(id), Some(Value::Text(id)))
                }
                "real2" | "real3" | "real4" | "rotation" => {
                    let mut lanes = [0.0; 4];
                    let words = v.get("starts").map_or(&[][..], Json::list);
                    // Each word holds two reals, the first in its low half.
                    for (pair, word) in lanes.chunks_mut(2).zip(words) {
                        let word = bits(word).unwrap_or(0);
                        for (lane, half) in pair.iter_mut().zip([word, word >> 32]) {
                            *lane = f32::from_bits(half as u32);
                        }
                    }
                    (
                        Kind::Vector,
                        words
                            .iter()
                            .all(|w| bits(w).is_some())
                            .then_some(Value::Vector(lanes)),
                    )
                }
                kind => {
                    let bits = start.map_or(Some(0), bits);
                    match kind {
                        "int" => (Kind::Int, bits.map(|b| Value::Int(b as i32))),
                        "real" => (
                            Kind::Real,
                            bits.map(|b| Value::Real(f32::from_bits(b as u32))),
                        ),
                        "flag" | "bool" => (Kind::Flag, bits.map(|b| Value::Flag(b != 0))),
                        "symbol" | "actor" => (Kind::Symbol, bits.map(Value::Symbol)),
                        _ => {
                            self.bad(format_args!("the variable '{name}' has an unknown type"));
                            (Kind::Int, Some(Value::Int(0)))
                        }
                    }
                }
            };
            if value.is_none() {
                self.bad(format_args!(
                    "the variable '{name}' doesn't start with 16 hex digits"
                ));
            }
            let hash = v.get("hash").and_then(bits).unwrap_or(0);
            variables.push(Variable {
                name: name.into(),
                hash,
                kind,
            });
            values.push(value.unwrap_or_default());
        }
        (variables, values)
    }

    /// Steps are named by their ids in values and messages, so each must be there once.
    fn find_calls(&mut self) {
        let mut ids = HashSet::new();
        for step in self.list("steps") {
            let id = step.get("id").and_then(Json::text).unwrap_or("");
            if !ids.insert(id) {
                self.bad(format_args!("two steps have the id '{}'", plain(id)));
            }
            if step.get("do").and_then(Json::text) == Some("CallFunction") {
                self.call_ids.insert(id, self.call_ids.len() as u16);
            }
        }
    }

    fn functions(&mut self) -> Vec<Function> {
        let steps = self.list("steps").len();
        let mut functions = Vec::new();
        for f in self.list("functions") {
            let hash = |key| f.get(key).and_then(Json::hash).unwrap_or(0);
            if f.get("params").is_some_and(|p| p.list().len() > PARAMS) {
                self.bad(format_args!(
                    "the function '{}' has more than {PARAMS} inputs",
                    text_or(f, "name", "?")
                ));
            }
            let step = f
                .get("step")
                .and_then(|s| target(s, steps))
                .unwrap_or_else(|| {
                    self.bad(format_args!(
                        "the function '{}' starts nowhere",
                        text_or(f, "name", "?")
                    ));
                    NOWHERE
                });
            functions.push(Function {
                hashes: [hash("hash"), hash("alias")],
                step,
            });
        }
        functions
    }

    fn starts(&mut self) -> Vec<Start> {
        let steps = self.list("steps").len();
        let mut starts = Vec::new();
        for (k, s) in self.list("starts").iter().enumerate() {
            match self.start(s, steps) {
                Ok(start) => starts.push(start),
                Err(why) => self.bad(format_args!("start {k}: {why}")),
            }
        }
        starts
    }

    fn start(&mut self, s: &Json, steps: usize) -> Result<Start, String> {
        let on = match s.get("on").and_then(Json::text) {
            Some("init") => On::Init,
            Some("start") => On::Start,
            Some("event") => On::Event(s.get("event").and_then(Json::hash).ok_or("no event")?),
            _ => return Err("'on' is init, start or event".into()),
        };
        let step = s
            .get("step")
            .and_then(|x| target(x, steps))
            .filter(|x| *x != NOWHERE)
            .ok_or("leads nowhere")?;
        let limit = match self.set_value(s.get("limit"))? {
            None => u32::MAX,
            Some(Value::Int(n)) => n.max(0) as u32,
            Some(_) => return Err("the limit is a whole number".into()),
        };
        let once = match self.set_value(s.get("once"))? {
            None => false,
            Some(Value::Flag(once)) => once,
            Some(_) => return Err("'once' is true or false".into()),
        };
        let nodes = self.nodes.len();
        Ok(Start {
            on,
            step,
            actor: self.filter(s.get("actor"))?,
            component: self.filter(s.get("component"))?,
            gate: self.arg(s.get("shouldexecute"), nodes)?,
            limit,
            once,
        })
    }

    /// An input that can't be worked out while the script runs.
    fn set_value(&mut self, json: Option<&Json>) -> Result<Option<Value>, String> {
        Ok(match self.arg(json, 0)? {
            Arg::Literal(k) => Some(self.literals.get(k as usize).copied().unwrap_or_default()),
            _ => None,
        })
    }

    /// An input for which a set value of all bits means "anybody".
    fn filter(&mut self, json: Option<&Json>) -> Result<Arg, String> {
        Ok(match self.arg(json, self.nodes.len())? {
            Arg::Literal(k)
                if self
                    .literals
                    .get(k as usize)
                    .is_none_or(|v| v.symbol() == u64::MAX) =>
            {
                Arg::None
            }
            arg => arg,
        })
    }

    /// One input. It may use only nodes before number `below`: no circles, and each one's depth is known by then.
    fn arg(&mut self, json: Option<&Json>, below: usize) -> Result<Arg, String> {
        let (kind, v) = match json {
            None | Some(Json::Null) => return Ok(Arg::None),
            Some(json) => match json.object() {
                [(kind, value)] => (kind.as_ref(), value),
                _ => return Err("an input has one kind and one value".into()),
            },
        };
        let real = |j: &Json| j.number().map(|n| n as f32).filter(|r| r.is_finite());
        let value = match kind {
            "x" => {
                let n = index(Some(v), below)
                    .ok_or("a value is used that isn't there, or before it exists")?;
                return Ok(self.use_node(n));
            }
            "i" => Value::Int(
                v.whole()
                    .and_then(|n| i32::try_from(n).ok())
                    .ok_or("a whole number was expected")?,
            ),
            "r" => Value::Real(real(v).ok_or("a number was expected")?),
            "b" => match v {
                Json::Flag(b) => Value::Flag(*b),
                _ => return Err("true or false was expected".into()),
            },
            "s" | "a" => Value::Symbol(v.hash().ok_or("16 hex digits were expected")?),
            "t" => {
                let text = v
                    .text()
                    .filter(|t| t.len() <= Text::MAX)
                    .ok_or("a text of at most 63 bytes was expected")?;
                Value::Text(self.new_text(Text::new(text)))
            }
            "v" => {
                let mut lanes = [0.0; 4];
                let numbers = v.list();
                if !(2..=4).contains(&numbers.len()) {
                    return Err("2 to 4 numbers were expected".into());
                }
                for (lane, n) in lanes.iter_mut().zip(numbers) {
                    *lane = real(n).ok_or("a number was expected")?;
                }
                Value::Vector(lanes)
            }
            other => return Err(format!("an unknown kind of input '{}'", plain(other))),
        };
        Ok(self.literal(value))
    }

    fn use_node(&mut self, n: usize) -> Arg {
        if !self.used.insert(n) {
            if let Some(node) = self.nodes.get_mut(n) {
                node.shared = true;
            }
        }
        Arg::Node(n as u32)
    }

    fn input(&mut self, inputs: Inputs, name: &str) -> Result<Arg, String> {
        self.arg(inputs.and_then(|i| i.get(name)), self.nodes.len())
            .map_err(|why| format!("input '{name}': {why}"))
    }

    fn lanes(&mut self, inputs: Inputs, name: &str) -> Result<Option<[Arg; 4]>, String> {
        let mut lanes = [Arg::None; 4];
        for (lane, letter) in lanes.iter_mut().zip(LANES) {
            *lane = self.input(inputs, &format!("{name}.{letter}"))?;
        }
        Ok(lanes.iter().any(|l| *l != Arg::None).then_some(lanes))
    }

    /// Notes inputs with a meaning that nobody here understands. One left at "nothing" is no loss.
    fn note_unknown(&mut self, name: &str, inputs: Inputs, known: &[&str], at: &str) {
        for (input, value) in inputs.map_or(&[][..], Json::object) {
            let idle = matches!(value, Json::Null)
                || matches!(value.get("b"), Some(Json::Flag(false)))
                || ["s", "a"]
                    .iter()
                    .any(|k| value.get(k).and_then(Json::hash) == Some(u64::MAX));
            if !known.contains(&input.as_ref()) && !idle {
                self.lacks(format!(
                    "{} with its input '{}' set ({at})",
                    plain(name),
                    plain(input)
                ));
            }
        }
    }

    /// The host's step and its inputs in the host's order.
    fn host_step(
        &mut self,
        name: &str,
        output: &str,
        inputs: Inputs,
        at: &str,
    ) -> Result<Option<(usize, Span)>, String> {
        let Some(&row) = self.host.get(&(name, output)) else {
            let dot = if output.is_empty() { "" } else { "." };
            self.lacks(format!("{}{dot}{} ({at})", plain(name), plain(output)));
            return Ok(None);
        };
        let known = H::steps().get(row).map_or(&[][..], |s| s.inputs);
        if known.len() > MOST_INPUTS {
            return Err(format!(
                "the server's step has more than {MOST_INPUTS} inputs"
            ));
        }
        self.note_unknown(name, inputs, known, at);
        let mut args = Vec::with_capacity(known.len());
        for input in known {
            args.push(self.input(inputs, input)?);
        }
        Ok(Some((row, self.span_of_set(args))))
    }

    /// Notes something the server lacks. The list goes into a log, so even a huge program can't make it endless.
    fn lacks(&mut self, what: String) {
        match self.missing.len() {
            MOST_MISSING => self.missing.push("and more".into()),
            n if n < MOST_MISSING => self.missing.push(what),
            _ => {}
        }
    }

    /// Leaves out what isn't set at the end: a missing input reads as nothing anyway, and rows of them fill the memory.
    fn span_of_set(&mut self, mut args: Vec<Arg>) -> Span {
        while args.last() == Some(&Arg::None) {
            args.pop();
        }
        self.span(args)
    }

    fn node(&mut self, k: usize, json: &Json, variables: &[Variable]) {
        let (node, price) = self.read_node(json, k, variables).unwrap_or_else(|why| {
            self.bad(format_args!("value {k}: {why}"));
            (Node::Known(Value::None), 0)
        });
        let mut depth = 0;
        let mut steady = match &node {
            Node::Ask(..) | Node::AskText(..) | Node::Elsewhere(..) => false,
            Node::Own(own, _) => *own == Own::Round,
            _ => true,
        };
        let mut look = |arg: &Arg| {
            if let Arg::Node(n) = arg {
                depth = depth.max(self.depths.get(*n as usize).copied().unwrap_or(0));
                steady &= self.nodes.get(*n as usize).is_some_and(|n| n.steady);
            }
        };
        match &node {
            Node::Sum(_, args)
            | Node::Lazy(_, args)
            | Node::Own(_, args)
            | Node::Letters(_, args, _) => args.iter().for_each(look),
            Node::Ask(_, _, span) | Node::AskText(_, _, span, _) => {
                let from = span.from as usize;
                self.args
                    .get(from..)
                    .unwrap_or(&[])
                    .iter()
                    .take(span.count as usize)
                    .for_each(look);
            }
            Node::Elsewhere(a, ..) => [a.actor, a.component, a.hash].iter().for_each(look),
            Node::Lane(arg, _) => look(arg),
            _ => {}
        }
        if depth >= self.limits.value_depth {
            self.bad(format_args!(
                "value {k} is nested deeper than {}",
                self.limits.value_depth
            ));
        }
        self.depths.push(depth + 1);
        self.nodes.push(Priced {
            node,
            price: price.saturating_add(1),
            steady,
            shared: false,
        });
    }

    fn read_node(
        &mut self,
        json: &Json,
        k: usize,
        variables: &[Variable],
    ) -> Result<(Node<H>, u32), String> {
        let name = json.at(1).and_then(Json::text).unwrap_or("");
        let node = match json.at(0).and_then(Json::text).unwrap_or("") {
            "var" => Node::Variable(
                index(json.at(1), variables.len()).ok_or("a variable that doesn't exist")? as u16,
            ),
            "param" => {
                Node::Param(index(json.at(1), PARAMS).ok_or("an input past the 12th")? as u8)
            }
            "out" => {
                let call = *self
                    .call_ids
                    .get(name)
                    .ok_or("the result of a call that doesn't exist")?;
                Node::Result {
                    call,
                    output: index(json.at(2), PARAMS).ok_or("an output past the 12th")? as u8,
                }
            }
            "lane" => {
                let of = index(json.at(1), k).ok_or("a value is used before it exists")?;
                Node::Lane(
                    self.use_node(of),
                    index(json.at(2), 4).ok_or("a vector has at most 4 numbers")? as u8,
                )
            }
            "op" => {
                let (op, ports) = ops::find(name)
                    .ok_or_else(|| format!("the operator '{}' isn't known", plain(name)))?;
                let inputs = json.at(2);
                if let Some((p, _)) = inputs
                    .iter()
                    .flat_map(|i| i.object())
                    .find(|(p, _)| !ports.contains(&p.as_ref()))
                {
                    return Err(format!("the operator '{name}' has no input '{}'", plain(p)));
                }
                let mut args = [Arg::None; 3];
                for (arg, port) in args.iter_mut().zip(ports) {
                    *arg = self.input(inputs, port)?;
                }
                let node = match op {
                    Op::Sum(sum) => Node::Sum(sum, args),
                    Op::Lazy(lazy) => Node::Lazy(lazy, args),
                    Op::Own(own) => Node::Own(own, args),
                    Op::Letters(l) => {
                        let id = if op.gives_text() {
                            self.new_text(Text::EMPTY)
                        } else {
                            TextId(u32::MAX)
                        };
                        Node::Letters(l, args, id)
                    }
                };
                return Ok((node, op.price()));
            }
            "ask" => {
                return self.ask(
                    name,
                    json.at(2).and_then(Json::text).unwrap_or(""),
                    json.at(3),
                    k,
                );
            }
            _ => return Err("an unknown kind of value".into()),
        };
        Ok((node, 0))
    }

    fn ask(
        &mut self,
        name: &str,
        output: &str,
        inputs: Inputs,
        k: usize,
    ) -> Result<(Node<H>, u32), String> {
        if name.starts_with("ExternalScript") && name.ends_with("Expression") {
            let lane = LANES
                .iter()
                .position(|l| output.strip_prefix("output.") == Some(*l))
                .map(|k| k as u8);
            let id = if name.contains("String") {
                self.new_text(Text::EMPTY)
            } else {
                TextId(u32::MAX)
            };
            return Ok((
                Node::Elsewhere(self.address(inputs, &["variablename", "name"])?, lane, id),
                0,
            ));
        }
        // What the interpreter knows by itself.
        match (name, output) {
            (_, "isserver" | "isdedicatedserver") => {
                return Ok((Node::Known(Value::Flag(true)), 0));
            }
            ("EventActivatingActorNodeIDExpression", _) => return Ok((Node::Sender, 0)),
            _ => {}
        }
        let nothing = Ok((Node::Known(Value::None), 0));
        let Some((row, args)) = self.host_step(name, output, inputs, &format!("value {k}"))? else {
            return nothing;
        };
        let Some(step) = H::steps().get(row) else {
            return nothing;
        };
        let node = match step.does {
            Does::Ask(ask) => Node::Ask(ask, row as u16, args),
            Does::AskText(ask) => Node::AskText(ask, row as u16, args, self.new_text(Text::EMPTY)),
            Does::Act(_) => return Err(format!("'{name}' does something, it doesn't answer")),
        };
        Ok((node, step.price))
    }

    fn address(&mut self, inputs: Inputs, hash: &[&str]) -> Result<Address, String> {
        let there = |name: &&&str| inputs.is_some_and(|i| i.get(name).is_some());
        let hash = hash.iter().find(there).copied().unwrap_or("name");
        Ok(Address {
            actor: self.input(inputs, "actor")?,
            component: self.input(inputs, "component")?,
            hash: self.input(inputs, hash)?,
        })
    }

    fn step(
        &mut self,
        s: &'a Json<'a>,
        variables: &[Variable],
        functions: usize,
    ) -> Option<Step<H>> {
        let steps = self.steps;
        let id = text_or(s, "id", "?");
        let name = text_or(s, "do", "?");
        let exits = s.get("next").map_or(&[][..], Json::list);
        let next: Option<Box<[u32]>> = exits.iter().map(|x| target(x, steps)).collect();
        let what = match next {
            None => Err("leads to a step that doesn't exist".to_string()),
            Some(n) if n.len() > MOST_EXITS => Err(format!("has more than {MOST_EXITS} exits")),
            Some(next) => self
                .what(s, &name, &id, next.len(), variables, functions)
                .map(|what| (what, next)),
        };
        match what {
            Ok((what, next)) => Some(Step {
                what,
                next,
                id: id.into(),
                name: name.into(),
            }),
            Err(why) => {
                self.bad(format_args!("step {id} ({name}): {why}"));
                None
            }
        }
    }

    fn what(
        &mut self,
        s: &'a Json<'a>,
        name: &str,
        id: &str,
        exits: usize,
        variables: &[Variable],
        functions: usize,
    ) -> Result<Do<H>, String> {
        let inputs = s.get("in");
        Ok(match name {
            "Branch" => Do::Branch(self.input(inputs, "condition")?),
            "SetVariable" => {
                let variable = index(s.get("var"), variables.len())
                    .ok_or("a variable that doesn't exist")? as u16;
                match self.lanes(inputs, "value")? {
                    Some(lanes) => Do::SetLanes(variable, lanes),
                    None => Do::Set(variable, self.input(inputs, "value")?),
                }
            }
            "DelayNode" => Do::Delay(self.input(inputs, "time")?),
            "RandomDelayNode" => {
                Do::RandomDelay(self.input(inputs, "time.l")?, self.input(inputs, "time.h")?)
            }
            "WaitAFrameNode" => Do::NextFrame,
            "WaitUntil" => Do::Until(self.input(inputs, "condition")?),
            "WaitForEvent" => {
                let event = match self.input(inputs, "event")? {
                    Arg::Literal(k) => self.literals.get(k as usize).map(|v| v.symbol()),
                    _ => None,
                };
                Do::WaitEvent {
                    event: event.ok_or("the name of an event was expected")?,
                    actor: self.filter(inputs.and_then(|i| i.get("actor")))?,
                }
            }
            "While" => Do::While(self.input(inputs, "condition")?),
            "Repeat" => Do::Repeat(self.input(inputs, "value")?),
            "ForLoop" => Do::For(self.input(inputs, "count")?),
            "Fork" => Do::Fork,
            "Join" => Do::Join(self.input(inputs, "count")?, self.counter()),
            "Toggle" => Do::Toggle(self.counter()),
            "Random" => Do::Chance,
            "Shuffle" if exits > 30 => return Err("has more than 30 exits".into()),
            "Shuffle" => Do::Shuffle(self.counter()),
            "Switch" => {
                let mut cases = Vec::new();
                for case in s.get("cases").map_or(&[][..], Json::list) {
                    let symbol = case
                        .at(0)
                        .and_then(Json::hash)
                        .ok_or("a case without its symbol")?;
                    let exit = case
                        .at(1)
                        .and_then(|e| target(e, MOST_EXITS))
                        .ok_or("a case without its exit")?;
                    cases.push((symbol, exit));
                }
                Do::Switch(self.input(inputs, "value")?, cases.into())
            }
            "CallFunction" => {
                let function =
                    index(s.get("fn"), functions).ok_or("a function that doesn't exist")? as u16;
                let args = self.params(inputs)?;
                self.calls += 1;
                Do::Call {
                    function,
                    call: self.calls - 1,
                    args,
                }
            }
            "CallExternalFunction" => Do::CallElsewhere {
                to: self.address(inputs, &["function"])?,
                wait: self.input(inputs, "wait")?,
                args: self.params(inputs)?,
            },
            _ if name.starts_with("SetFunctionOutput") => {
                let output = index(s.get("param"), PARAMS).ok_or("an output past the 12th")? as u8;
                Do::Give(output, self.input(inputs, "value")?)
            }
            "PlayTimeline" => self.timeline(s)?,
            "SendEvent" => Do::SendHere {
                event: self.input(inputs, "event")?,
                sender: self.input(inputs, "actor")?,
                component: self.input(inputs, "component")?,
            },
            "SendEventNode" | "SendEventGlobalNode" => {
                self.note_unknown(
                    name,
                    inputs,
                    &["name", "actor", "component"],
                    &format!("step {id}"),
                );
                let (event, actor) = (self.input(inputs, "name")?, self.input(inputs, "actor")?);
                let component = self.input(inputs, "component")?;
                if name == "SendEventNode" {
                    Do::SendActor {
                        event,
                        to: actor,
                        component,
                    }
                } else {
                    Do::SendAll {
                        event,
                        sender: actor,
                        component,
                    }
                }
            }
            _ if name.starts_with("SetExternalScript") => {
                let to = self.address(inputs, &["name", "variablename"])?;
                match self.lanes(inputs, "value")? {
                    Some(lanes) => Do::SetLanesElsewhere(to, lanes),
                    None => Do::SetElsewhere(to, self.input(inputs, "value")?),
                }
            }
            "End" => Do::End,
            _ => {
                let Some((row, args)) = self.host_step(name, "", inputs, &format!("step {id}"))?
                else {
                    return Ok(Do::Skip);
                };
                match H::steps().get(row).map(|step| (step.does, step.price)) {
                    Some((Does::Act(act), price)) => Do::Act {
                        act,
                        row: row as u16,
                        args,
                        price,
                    },
                    _ => return Err("only answers, it doesn't do anything".into()),
                }
            }
        })
    }

    fn counter(&mut self) -> u16 {
        self.counters += 1;
        self.counters - 1
    }

    fn params(&mut self, inputs: Inputs) -> Result<Span, String> {
        let mut args = Vec::with_capacity(PARAMS);
        for k in 0..PARAMS {
            args.push(self.input(inputs, &format!("p{k}"))?);
        }
        Ok(self.span_of_set(args))
    }

    fn timeline(&mut self, s: &Json) -> Result<Do<H>, String> {
        let steps = self.steps;
        let mut clips = Vec::new();
        let mut last = 0;
        for clip in s.get("clips").map_or(&[][..], Json::list) {
            let ms = |k| {
                clip.at(k)
                    .and_then(Json::whole)
                    .filter(|ms| (0..=HOUR_MS).contains(ms))
            };
            let (Some(from), Some(to)) = (ms(0), ms(1)) else {
                return Err("a clip lies within an hour".into());
            };
            let step = clip
                .at(2)
                .and_then(|x| target(x, steps))
                .ok_or("a clip that leads nowhere")?;
            clips.push((from * 1000, step));
            last = last.max(to * 1000);
        }
        clips.sort_by_key(|c| c.0);
        Ok(Do::Timeline(clips.into(), last))
    }

    /// Finds the inputs and outputs that can be a text: declared so, or given one somewhere in this script.
    fn text_params(&self, steps: &[Step<H>], variables: &[Variable]) -> [Option<u8>; PARAMS] {
        let mut text = [false; PARAMS];
        for f in self.list("functions") {
            for (is_text, kind) in text
                .iter_mut()
                .zip(f.get("params").map_or(&[][..], Json::list))
            {
                *is_text |= kind.text() == Some("string");
            }
        }
        loop {
            let before = text;
            let mut nodes: Vec<bool> = Vec::with_capacity(self.nodes.len());
            let given = |nodes: &[bool], arg: &Arg| match arg {
                Arg::None => false,
                Arg::Literal(k) => matches!(self.literals.get(*k as usize), Some(Value::Text(_))),
                Arg::Node(n) => nodes.get(*n as usize).copied().unwrap_or(false),
            };
            for priced in &self.nodes {
                nodes.push(match &priced.node {
                    Node::Variable(v) => matches!(
                        variables.get(usize::from(*v)).map(|v| v.kind),
                        Some(Kind::Text(_))
                    ),
                    Node::Param(k) | Node::Result { output: k, .. } => {
                        text.get(usize::from(*k)).copied().unwrap_or(false)
                    }
                    Node::Lazy(Lazy::Select | Lazy::Then, [_, b, c]) => {
                        given(&nodes, b) || given(&nodes, c)
                    }
                    Node::Letters(_, _, id) | Node::AskText(.., id) | Node::Elsewhere(.., id) => {
                        id.0 != u32::MAX
                    }
                    _ => false,
                });
            }
            for step in steps {
                match &step.what {
                    Do::Call { args, .. } | Do::CallElsewhere { args, .. } => {
                        let args = self
                            .args
                            .iter()
                            .skip(args.from as usize)
                            .take(args.count as usize);
                        text.iter_mut()
                            .zip(args)
                            .for_each(|(t, arg)| *t |= given(&nodes, arg));
                    }
                    Do::Give(k, arg) => {
                        if let Some(t) = text.get_mut(usize::from(*k)) {
                            *t |= given(&nodes, arg);
                        }
                    }
                    _ => {}
                }
            }
            if text == before {
                break;
            }
        }
        let mut lanes = 0;
        text.map(|t| {
            lanes += u8::from(t);
            t.then(|| lanes - 1)
        })
    }
}

/// A step to go to: -1 for "the thread ends", else one that is there.
fn target(json: &Json, steps: usize) -> Option<u32> {
    match json.whole()? {
        -1 => Some(NOWHERE),
        n => u32::try_from(n).ok().filter(|n| (*n as usize) < steps),
    }
}
