//! What the server brings: a method for each step it can do.

use crate::value::{Text, Value};

/// The server's side. It grows by one row and one method for each kind of step it learns.
///
/// Nothing in here may wait for a file or the network: it runs inside the match's frame.
pub trait Host: Sized + 'static {
    /// Every step this server has, each with the method that does it.
    fn steps() -> &'static [HostStep<Self>];

    /// Asked every 64 steps and questions. True: the scripts' time on the server's clock is used up, the rest waits for
    /// the next frame. The interpreter has no clock of its own.
    fn out_of_time(&mut self) -> bool {
        false
    }

    /// A script sent this event to an object (`to`) or to all scripts. They get it by themselves; this is for the
    /// server's own rules, which some scripts ask for things this way.
    fn sent(&mut self, event: &Event, to: Option<u64>) {
        let _ = (event, to);
    }
}

/// Something that happened: a player joined, a zone was entered, a script says so.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    /// The name hash, see [`symbol`](crate::symbol).
    pub name: u64,
    /// The object or player it is about, or [`Event::NOBODY`].
    pub sender: u64,
    /// The script or part of an object that sent it, or [`Event::NOBODY`]. Scripts can listen to one sender only.
    pub module: u64,
}

impl Event {
    /// The game's word for "no actor" and "no component": all bits set.
    pub const NOBODY: u64 = u64::MAX;

    pub fn new(name: u64, sender: u64) -> Event {
        Event {
            name,
            sender,
            module: Event::NOBODY,
        }
    }
}

/// How a step went.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    /// Go on by exit 0.
    Done,
    /// Go on by this exit.
    Exit(u8),
    /// Not finished: ask again next frame.
    Wait,
    /// One of the server's own limits is reached and the step was dropped. Goes on by exit 0, as a fault of the script.
    Dropped,
}

pub(crate) type AskFn<H> = fn(&mut H, &Call) -> Value;
pub(crate) type AskTextFn<H> = fn(&mut H, &Call) -> Text;
pub(crate) type ActFn<H> = fn(&mut H, &Call) -> Act;

pub(crate) enum Does<H> {
    Ask(AskFn<H>),
    AskText(AskTextFn<H>),
    Act(ActFn<H>),
}

// Derived, these would ask for the same of H.
impl<H> Clone for Does<H> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<H> Copy for Does<H> {}

/// One step the server can do: its name in the game, its inputs in the order the method wants them, and the method.
pub struct HostStep<H> {
    pub name: &'static str,
    /// Which answer, for a step that gives several; empty for one that acts.
    pub output: &'static str,
    pub inputs: &'static [&'static str],
    pub price: u32,
    pub(crate) does: Does<H>,
}

impl<H> HostStep<H> {
    /// A step that answers a question.
    pub const fn ask(
        name: &'static str,
        output: &'static str,
        inputs: &'static [&'static str],
        method: fn(&mut H, &Call) -> Value,
    ) -> Self {
        HostStep {
            name,
            output,
            inputs,
            price: 0,
            does: Does::Ask(method),
        }
    }

    /// A step that answers with a text.
    pub const fn ask_text(
        name: &'static str,
        output: &'static str,
        inputs: &'static [&'static str],
        method: fn(&mut H, &Call) -> Text,
    ) -> Self {
        HostStep {
            name,
            output,
            inputs,
            price: 0,
            does: Does::AskText(method),
        }
    }

    /// A step that does something.
    pub const fn act(
        name: &'static str,
        inputs: &'static [&'static str],
        method: fn(&mut H, &Call) -> Act,
    ) -> Self {
        HostStep {
            name,
            output: "",
            inputs,
            price: 0,
            does: Does::Act(method),
        }
    }

    /// Units of work besides the one every step costs: one for each started 16 players or objects it looks through.
    pub const fn price(mut self, units: u32) -> Self {
        self.price = units;
        self
    }
}

/// A step as the server sees it: who asks, and with which inputs. An input the script leaves out is 0, false or empty.
pub struct Call<'a> {
    /// Which row of [`Host::steps`] this is.
    pub step: usize,
    /// Which row of the map's scripts asks.
    pub script: usize,
    /// The object the script sits on.
    pub actor: u64,
    /// The script's own hash.
    pub module: u64,
    /// Whom the event was about that began this thread, or [`Event::NOBODY`].
    pub sender: u64,
    pub now_us: i64,
    /// How long the thread has been at this step.
    pub in_step_us: i64,
    pub(crate) inputs: &'a [Value],
    pub(crate) texts: &'a [Text],
}

impl Call<'_> {
    pub fn input(&self, k: usize) -> Value {
        self.inputs.get(k).copied().unwrap_or_default()
    }

    pub fn int(&self, k: usize) -> i32 {
        self.input(k).int()
    }

    pub fn real(&self, k: usize) -> f32 {
        self.input(k).real()
    }

    pub fn flag(&self, k: usize) -> bool {
        self.input(k).flag()
    }

    pub fn symbol(&self, k: usize) -> u64 {
        self.input(k).symbol()
    }

    pub fn vector(&self, k: usize) -> [f32; 4] {
        self.input(k).vector()
    }

    pub fn text(&self, k: usize) -> &str {
        match self.input(k) {
            Value::Text(id) => self.texts.get(id.0 as usize).map_or("", Text::as_str),
            _ => "",
        }
    }
}
