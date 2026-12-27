//! Steps about an object's blackboard: named values that several scripts share. (See `scripts` for how these files work.)
//!
//! In the game only values that the level gives the blackboard can be written. A map file doesn't list them, so here any
//! can, and one nobody has written yet is no, 0 or empty.

use echo_script::{Act, Call, HostStep, Text, Value, symbol};

use super::steps_maths::lanes;
use super::steps_objects::objects::{Turn, about, from_angles, whole_turn};
use super::steps_objects::{four, numbers, own_if_unset};
use super::*;

/// Values a match keeps, at most.
const MOST: usize = 4096;
const OF_VALUE: &[&str] = &["actor", "component", "valuename"];

const EDIT: &[&str] = &[
    "actor", "component", "valuename", "valtype", "flagval", "intval", "realval", "symbolval", "actorval", "stringval", "real2val", "real2val.x",
    "real2val.y", "real3val", "real3val.x", "real3val.y", "real3val.z", "real4val", "real4val.x", "real4val.y", "real4val.z", "real4val.w",
    "rotation", "rotation.x", "rotation.y", "rotation.z", "rotation.w", "axis", "axis.x", "axis.y", "axis.z", "angle", "pitch", "yaw", "roll",
    "rotationmode",
];

/// What `valtype` says, the value among the inputs, and the event all scripts hear of a change.
const TYPES: [(u64, fn(&Call) -> Value, u64); 10] = [
    (symbol("FLAG"), |c| c.input(4), symbol("delegate_OnBlackboardFlagChanged")),
    (symbol("INT"), |c| c.input(5), symbol("delegate_OnBlackboardIntegerChanged")),
    (symbol("REAL"), |c| c.input(6), symbol("delegate_OnBlackboardRealChanged")),
    (symbol("SYMBOL"), |c| c.input(7), symbol("delegate_OnBlackboardSymbolChanged")),
    (symbol("ACTOR"), |c| c.input(8), symbol("delegate_OnBlackboardActorChanged")),
    (symbol("STRING"), |c| c.input(9), symbol("delegate_OnBlackboardStringChanged")),
    (symbol("REAL2"), |c| Value::Vector(four(&lanes::<2>(c, 10))), symbol("delegate_OnBlackboardReal2Changed")),
    (symbol("REAL3"), |c| Value::Vector(four(&lanes::<3>(c, 13))), symbol("delegate_OnBlackboardReal3Changed")),
    (symbol("REAL4"), |c| Value::Vector(lanes(c, 17)), symbol("delegate_OnBlackboardReal4Changed")),
    (symbol("ROTATION"), |c| Value::Vector(turn(c)), symbol("delegate_OnBlackboardRotationChanged")),
];

#[derive(Default)]
pub struct State {
    /// By object and name.
    values: HashMap<(u64, u64), Entry>,
    unwritten_said: bool,
}

struct Entry {
    /// Its `valtype`.
    kind: u64,
    value: Value,
    text: Text,
}

pub fn steps() -> Vec<HostStep<Session>> {
    let mut rows = vec![
        HostStep::act("EditBlackboardValueNode", EDIT, edit).price(1),
        HostStep::ask("BlackboardValueExistsExpression", "valueexists", &["actor", "component", "valuename", "valuetype"], |s, c| {
            let entry = s.scripts.state.blackboard.values.get(&(own_if_unset(c, 0), c.symbol(2)));
            Value::Flag(entry.is_some_and(|e| e.kind == c.symbol(3)))
        }),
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
    ];
    rows.extend(numbers!("BlackboardReal2Expression", "real2val", OF_VALUE, |s: &mut Session, c: &Call| several(s, c), 0 "x", 1 "y"));
    rows.extend(numbers!("BlackboardReal3Expression", "real3val", OF_VALUE, |s: &mut Session, c: &Call| several(s, c)));
    rows.extend(numbers!("BlackboardReal4Expression", "real4val", OF_VALUE, |s: &mut Session, c: &Call| several(s, c), 0 "x", 1 "y", 2 "z", 3 "w"));
    rows
}

/// A turn as it is given: whole, about an axis (radians), or by its angles (degrees).
fn turn(c: &Call) -> Turn {
    let given = |inputs: std::ops::Range<usize>| inputs.into_iter().any(|k| c.input(k) != Value::None);
    if given(22..27) {
        whole_turn(lanes(c, 22))
    } else if given(27..32) {
        about(lanes(c, 27), c.real(31))
    } else {
        from_angles([c.real(32), c.real(33), c.real(34)])
    }
}

fn several(s: &mut Session, c: &Call) -> [f32; 4] {
    if let Value::Vector(v) = value(s, c) { v } else { [0.0; 4] }
}

fn edit(s: &mut Session, c: &Call) -> Act {
    let Some((kind, given, event)) = TYPES.iter().find(|t| t.0 == c.symbol(3)) else { return Act::Done };
    let object = own_if_unset(c, 0);
    let values = &mut s.scripts.state.blackboard.values;
    let key = (object, c.symbol(2));
    if values.len() >= MOST && !values.contains_key(&key) {
        return Act::Dropped;
    }
    values.insert(key, Entry { kind: *kind, value: given(c), text: Text::new(c.text(9)) });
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

    #[test]
    fn values_of_several_numbers_stay_too() {
        let mut s = match_with(&[(0, 0)]);
        let edit = |kind: &str, more: &str| format!(r#"{{"valuename": {{"s": "00000000000000aa"}}, "valtype": {{"s": "{:016x}"}}, {more}}}"#, symbol(kind));
        let there = |kind: &str| format!(r#"{{"valuename": {{"s": "00000000000000aa"}}, "valuetype": {{"s": "{:016x}"}}}}"#, symbol(kind));
        let of = r#"{"valuename": {"s": "00000000000000aa"}}"#;
        run(&mut s, "EditBlackboardValueNode", &edit("REAL3", r#""real3val.x": {"r": 1.0}, "real3val.z": {"r": 3.0}"#));
        let exists = "BlackboardValueExistsExpression";
        let got = answers(&mut s, &[("BlackboardReal3Expression", "real real3val.z", of), (exists, "valueexists", &there("REAL3")), (exists, "valueexists", &there("REAL2"))]);
        assert_eq!(got, [Value::Real(3.0), Value::Flag(true), Value::Flag(false)]);
        run(&mut s, "EditBlackboardValueNode", &edit("REAL2", r#""real2val.y": {"r": 5.0}"#));
        assert_eq!(answers(&mut s, &[("BlackboardReal2Expression", "real real2val.y", of)]), [Value::Real(5.0)]);
        run(&mut s, "EditBlackboardValueNode", &edit("ROTATION", r#""yaw": {"r": 180.0}"#));
        let turned = answers(&mut s, &[("BlackboardReal4Expression", "real real4val.y", of)])[0].real();
        assert!((turned - 1.0).abs() < 1e-5, "{turned}");
    }
}
