//! Small steps any script may use: prints, the value an event brought, sines, and what the server knows of an account
//! service it doesn't have. (See `scripts` for how these files work.)

use echo_script::{Call, HostStep, Text, Value};

use super::*;

pub fn steps() -> Vec<HostStep<Session>> {
    const CONFIG: &[&str] = &["type", "key", "defval"];
    const MEMBER: &[&str] = &["userid", "key", "defval"];
    vec![
        // The game writes the value in its log and hands it on. Here it is only handed on: any map could fill the log.
        HostStep::ask("PrintActorExpression", "value_out", &["scriptactor", "message"], |_, c| Value::Symbol(c.symbol(0))),
        HostStep::ask_text("PrintStringExpression", "output", &["input", "message"], |_, c| Text::new(c.text(0))),
        HostStep::ask("PrintReal2Expression", "output", PRINT_PAIR, |_, c| {
            let [x, y] = pair(c, 0);
            Value::Vector([x, y, 0.0, 0.0])
        }),
        HostStep::ask("PrintReal2Expression", "output.x", PRINT_PAIR, |_, c| Value::Real(pair(c, 0)[0])),
        HostStep::ask("PrintReal2Expression", "output.y", PRINT_PAIR, |_, c| Value::Real(pair(c, 0)[1])),
        // The first value of the event that began the thread.
        HostStep::ask("ThreadUserDataExpression", "symval", &[], |_, c| Value::Symbol(c.sender)),
        HostStep::ask("ThreadUserDataExpression", "intval", &[], |_, c| Value::Int(c.sender as i32)),
        HostStep::ask("SinDegreesExpression", "output", ANGLE, |_, c| Value::Real(angle(c).sin())),
        HostStep::ask("CosDegreesExpression", "output", ANGLE, |_, c| Value::Real(angle(c).cos())),
        // Without the service's files the game answers the same: nothing there, and the value the script brought.
        HostStep::ask("R15NetConfigIntExpression", "exists", CONFIG, |_, _| Value::Flag(false)),
        HostStep::ask("R15NetConfigIntExpression", "output", CONFIG, |_, c| Value::Int(c.int(2))),
        HostStep::ask("R15NetConfigStringExpression", "exists", CONFIG, |_, _| Value::Flag(false)),
        HostStep::ask_text("R15NetConfigStringExpression", "output", CONFIG, |_, c| Text::new(c.text(2))),
        HostStep::ask("R15NetConfigExpression", "received", &["type"], |_, _| Value::Flag(false)),
        HostStep::ask("R15NetConfigExpression", "refreshing", &["type"], |_, _| Value::Flag(false)),
        HostStep::ask_text("R15NetConfigExpression", "id", &["type"], |_, _| Text::EMPTY),
        HostStep::ask("R15NetLobbyMemberFlagExpression", "exists", MEMBER, |_, _| Value::Flag(false)),
        HostStep::ask("R15NetLobbyMemberFlagExpression", "output", MEMBER, |_, c| Value::Flag(c.flag(2))),
        HostStep::ask("R15NetLobbyMemberRealExpression", "exists", MEMBER, |_, _| Value::Flag(false)),
        HostStep::ask("R15NetLobbyMemberRealExpression", "output", MEMBER, |_, c| Value::Real(c.real(2))),
    ]
}

const PRINT_PAIR: &[&str] = &["input", "input.x", "input.y", "message"];
const ANGLE: &[&str] = &["input", "indegrees"];

/// Two numbers, given as one input or as the two after it.
fn pair(c: &Call, k: usize) -> [f32; 2] {
    match c.input(k) {
        Value::Vector([x, y, ..]) => [x, y],
        _ => [c.real(k + 1), c.real(k + 2)],
    }
}

/// In radians. Degrees, unless the script says otherwise.
fn angle(c: &Call) -> f32 {
    let in_radians = matches!(c.input(1), Value::Flag(false));
    if in_radians { c.real(0) } else { c.real(0).to_radians() }
}

#[cfg(test)]
mod tests {
    use super::super::steps_players::tests::{answers, match_with};
    use super::*;

    #[test]
    fn prints_hand_on_and_missing_files_give_the_scripts_own_value() {
        let mut s = match_with(&[(0, 0)]);
        let got = answers(
            &mut s,
            &[
                ("PrintReal2Expression", "output.y", r#"{"input": {"v": [3, 4]}}"#),
                ("SinDegreesExpression", "output", r#"{"input": {"r": 30.0}}"#),
                ("CosDegreesExpression", "output", r#"{"input": {"r": 0.0}, "indegrees": {"b": false}}"#),
                ("R15NetConfigIntExpression", "output", r#"{"defval": {"i": 7}}"#),
                ("R15NetConfigIntExpression", "exists", r#"{"defval": {"i": 7}}"#),
                ("R15NetLobbyMemberFlagExpression", "output", r#"{"defval": {"b": true}}"#),
            ],
        );
        assert_eq!(got[0], Value::Real(4.0));
        assert!((got[1].real() - 0.5).abs() < 1e-5);
        assert_eq!(got[2..], [Value::Real(1.0), Value::Int(7), Value::Flag(false), Value::Flag(true)]);
    }
}
