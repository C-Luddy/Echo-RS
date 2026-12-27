//! Steps about an object's blackboard: named values that several scripts share. (See `scripts` for how these files work.)
//!
//! In the game only values that the level gives the blackboard can be written. A map file doesn't list them, so here any
//! can, and one nobody has written yet is no, 0 or empty.

use echo_script::{Act, Call, HostStep, Text, Value, symbol};

use super::steps_objects::own_if_unset;
use super::*;

/// Values a match keeps, at most.
const MOST: usize = 4096;
const OF_VALUE: &[&str] = &["actor", "component", "valuename"];

/// What `valtype` says, the input with the value, and the event all scripts hear of a change.
const TYPES: [(u64, usize, u64); 6] = [
    (symbol("FLAG"), 4, symbol("delegate_OnBlackboardFlagChanged")),
    (symbol("INT"), 5, symbol("delegate_OnBlackboardIntegerChanged")),
    (symbol("REAL"), 6, symbol("delegate_OnBlackboardRealChanged")),
    (symbol("SYMBOL"), 7, symbol("delegate_OnBlackboardSymbolChanged")),
    (symbol("ACTOR"), 8, symbol("delegate_OnBlackboardActorChanged")),
    (symbol("STRING"), 9, symbol("delegate_OnBlackboardStringChanged")),
];

#[derive(Default)]
pub struct State {
    /// By object and name.
    values: HashMap<(u64, u64), Entry>,
    unwritten_said: bool,
}

struct Entry {
    value: Value,
    text: Text,
}

pub fn steps() -> Vec<HostStep<Session>> {
    vec![
        // `axis` and `rotation` go with types that no script here may set.
        HostStep::act(
            "EditBlackboardValueNode",
            &["actor", "component", "valuename", "valtype", "flagval", "intval", "realval", "symbolval", "actorval", "stringval", "axis.y", "rotation.w"],
            edit,
        )
        .price(1),
        HostStep::ask("BlackboardFlagExpression", "flagval", OF_VALUE, |s, c| Value::Flag(value(s, c).flag())),
        HostStep::ask("BlackboardIntExpression", "intval", OF_VALUE, |s, c| Value::Int(value(s, c).int())),
        HostStep::ask("BlackboardRealExpression", "realval", OF_VALUE, |s, c| Value::Real(value(s, c).real())),
        HostStep::ask("BlackboardSymbolExpression", "symbolval", OF_VALUE, |s, c| match value(s, c) {
            Value::None => Value::Symbol(Event::NOBODY),
            value => Value::Symbol(value.symbol()),
        }),
        HostStep::ask("BlackboardActorExpression", "actorval", OF_VALUE, |s, c| match value(s, c) {
            Value::None => Value::Symbol(Event::NOBODY),
            value => Value::Symbol(value.symbol()),
        }),
        // Which value the event is about.
        HostStep::ask("BlackboardDelegateValueNameExpression", "output", &[], |_, c| Value::Symbol(c.sender)),
        HostStep::ask_text("BlackboardStringExpression", "stringval", OF_VALUE, |s, c| entry(s, c).map_or(Text::EMPTY, |e| e.text)),
    ]
}

fn edit(s: &mut Session, c: &Call) -> Act {
    let Some((_, input, event)) = TYPES.iter().find(|t| t.0 == c.symbol(3)) else { return Act::Done };
    let object = own_if_unset(c, 0);
    let values = &mut s.scripts.state.blackboard.values;
    let key = (object, c.symbol(2));
    if values.len() >= MOST && !values.contains_key(&key) {
        return Act::Dropped;
    }
    values.insert(key, Entry { value: c.input(*input), text: Text::new(c.text(9)) });
    s.tell_scripts(Event { module: c.symbol(1), sender: c.symbol(2), ..Event::about(*event, object) });
    Act::Done
}

fn value(s: &mut Session, c: &Call) -> Value {
    entry(s, c).map_or(Value::None, |e| e.value)
}

fn entry<'s>(s: &'s mut Session, c: &Call) -> Option<&'s Entry> {
    let state = &mut s.scripts.state.blackboard;
    let found = state.values.get(&(own_if_unset(c, 0), c.symbol(2)));
    if found.is_none() && !std::mem::replace(&mut state.unwritten_said, true) {
        warn!(script = c.script, name = format_args!("{:016x}", c.symbol(2)), "a script asks a blackboard for a value nobody has written: it is 0 or empty (said once)");
    }
    found
}

#[cfg(test)]
mod tests {
    use super::super::steps_players::tests::{answers, match_with, run};
    use super::*;

    #[test]
    fn a_value_on_a_blackboard_stays_for_other_scripts() {
        let mut s = match_with(&[(0, 0)]);
        let of = |name: &str| format!(r#"{{"valuename": {{"s": "{name}"}}}}"#);
        let ask = |s: &mut Session, name: &str| answers(s, &[("BlackboardIntExpression", "intval", &of(name))])[0];
        assert_eq!(ask(&mut s, "00000000000000aa"), Value::Int(0));
        run(&mut s, "EditBlackboardValueNode", &format!(r#"{{"valuename": {{"s": "00000000000000aa"}}, "valtype": {{"s": "{:016x}"}}, "intval": {{"i": 7}}}}"#, symbol("INT")));
        assert_eq!(ask(&mut s, "00000000000000aa"), Value::Int(7));
        assert_eq!(ask(&mut s, "00000000000000bb"), Value::Int(0));
    }
}
