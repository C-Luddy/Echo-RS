//! The lobby owner's record: numbers by name that every player's game has a copy of. A dedicated server owns its lobby, so
//! its scripts write the record and `SNSLobbyOwnerState` takes it to the players. (See `scripts` for how these files work.)

use echo_script::{Act, Call, HostStep, Value};
use serde_json::json;

use super::*;

const MOST_ENTRIES: usize = 64;
/// Every change sends the whole record to everybody.
const BETWEEN_SENDS: Duration = Duration::from_millis(100);
/// What the server itself keeps in the record. The players' games go by it, so no script may change it.
const OF_THE_SERVER: [&str; 7] = ["battlepassstatgroup", "gametype", "ingame", "level", "starttime", "team", "user"];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Number {
    Int(i32),
    Real(f32),
}

#[derive(Default)]
pub struct State {
    entries: Vec<(String, Number)>,
    changed: bool,
    sent: Option<Instant>,
}

impl State {
    fn get(&self, key: &str) -> Option<Number> {
        self.entries.iter().find(|e| e.0 == key).map(|e| e.1)
    }

    fn set(&mut self, key: &str, number: Number) -> Act {
        let first = key.split('|').next().unwrap_or_default();
        if first.is_empty() || OF_THE_SERVER.contains(&first) {
            return Act::Dropped;
        }
        let is_full = self.entries.len() >= MOST_ENTRIES;
        match self.entries.iter_mut().find(|e| e.0 == key) {
            Some(entry) if entry.1 == number => return Act::Done,
            Some(entry) => entry.1 = number,
            None if is_full => return Act::Dropped,
            None => self.entries.push((key.to_owned(), number)),
        }
        self.changed = true;
        Act::Done
    }

    /// `a|b` is `b` within `a`, as everywhere in the game's own JSON.
    pub fn add_to(&self, record: &mut serde_json::Value) {
        'entries: for (key, number) in &self.entries {
            let mut place = &mut *record;
            for part in key.split('|') {
                let Some(within) = place.as_object_mut() else { continue 'entries };
                place = within.entry(part).or_insert_with(|| json!({}));
            }
            *place = match *number {
                Number::Int(n) => json!(n),
                Number::Real(x) => json!(x),
            };
        }
    }
}

pub fn steps() -> Vec<HostStep<Session>> {
    const ASK: &[&str] = &["key", "defval"];
    vec![
        HostStep::ask("R15NetLobbyOwnerIntExpression", "output", ASK, |s, c| Value::Int(int(s, c).unwrap_or_else(|| c.int(1)))),
        HostStep::ask("R15NetLobbyOwnerIntExpression", "exists", ASK, |s, c| Value::Flag(int(s, c).is_some())),
        HostStep::ask("R15NetLobbyOwnerRealExpression", "output", ASK, |s, c| Value::Real(real(s, c).unwrap_or_else(|| c.real(1)))),
        HostStep::ask("R15NetLobbyOwnerRealExpression", "exists", ASK, |s, c| Value::Flag(real(s, c).is_some())),
        HostStep::act("R15NetSetLobbyOwnerIntNode", &["key", "val"], |s, c| s.scripts.state.lobby_owner.set(c.text(0), Number::Int(c.int(1)))),
        HostStep::act("R15NetSetLobbyOwnerRealNode", &["key", "val"], |s, c| {
            let value = c.real(1);
            if value.is_finite() { s.scripts.state.lobby_owner.set(c.text(0), Number::Real(value)) } else { Act::Dropped }
        }),
    ]
}

fn int(s: &Session, c: &Call) -> Option<i32> {
    match c.text(0) {
        "gametype" => Some(s.info.mode as i32),
        "level" => Some(s.map_switch.map_or(s.info.level, |(level, _)| level) as i32),
        "starttime" => Some(s.start_time() as i32),
        key => match s.scripts.state.lobby_owner.get(key)? {
            Number::Int(n) => Some(n),
            Number::Real(_) => None,
        },
    }
}

fn real(s: &Session, c: &Call) -> Option<f32> {
    match s.scripts.state.lobby_owner.get(c.text(0))? {
        Number::Real(x) => Some(x),
        Number::Int(_) => None,
    }
}

/// Whether `after` has nothing to do.
pub fn settled(s: &Session) -> bool {
    !s.scripts.state.lobby_owner.changed
}

pub fn after(s: &mut Session) {
    let now = s.scripts.now();
    let state = &mut s.scripts.state.lobby_owner;
    if !state.changed || state.sent.is_some_and(|at| now.saturating_duration_since(at) < BETWEEN_SENDS) {
        return;
    }
    (state.changed, state.sent) = (false, Some(now));
    if !s.scripts.silent {
        s.publish_owner_state();
    }
}

#[cfg(test)]
mod tests {
    use super::super::steps_players::tests::match_with;
    use super::*;

    /// Guards what the players' games read: a script's values reach the record they get, and none of them can change what
    /// the server says of the match.
    #[test]
    fn a_scripts_values_reach_the_players() {
        let mut s = match_with(&[(0, TEAM_BLUE)]);
        let state = &mut s.scripts.state.lobby_owner;
        for (key, number) in [("rounds", Number::Int(5)), ("rules|time", Number::Real(90.5)), ("rounds", Number::Int(7))] {
            assert!(matches!(state.set(key, number), Act::Done));
        }
        for key in ["user", "user|0", "level", ""] {
            assert!(matches!(state.set(key, Number::Int(1)), Act::Dropped), "{key}");
        }
        assert_eq!((state.get("rounds"), state.get("round")), (Some(Number::Int(7)), None));
        let sent = s.owner_state();
        let json: serde_json::Value = serde_json::from_slice(&sent[1..sent.len() - 1]).unwrap();
        assert_eq!((&json["rounds"], &json["rules"]["time"]), (&json!(7), &json!(90.5)));
        assert_eq!(json["level"], json!(s.info.level as i64));

        let queued = |s: &mut Session| s.peers.values_mut().map(|p| std::mem::take(&mut p.t.queued_reliable).len()).sum::<usize>();
        queued(&mut s);
        assert!(!settled(&s));
        after(&mut s);
        assert_eq!(queued(&mut s), 1);
        s.scripts.state.lobby_owner.set("rounds", Number::Int(8));
        after(&mut s);
        assert_eq!(queued(&mut s), 0, "too soon after the last");
        assert!(!settled(&s), "but it isn't forgotten");
    }
}
