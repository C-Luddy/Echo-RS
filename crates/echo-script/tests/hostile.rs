//! Programs that mean harm. Each test guards one limit and fails without it. Work is counted, not timed, so a busy
//! computer changes nothing; only what could hang has a time limit.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::string_slice
)]

use std::sync::{Arc, mpsc};
use std::time::Duration;

use echo_script::{
    Act, Call, End, Event, Host, HostStep, Limits, Map, ProblemKind, Program, Row, Text, Value,
};

const TICK: i64 = 1_000_000 / 120;
const E1: u64 = 0xe1;
/// A step may go over the limit by what it costs itself, never by more.
const MOST_WORK: u32 = 60_000 + 10_000;

/// A server that writes down what it is told, and whose clock runs by the questions it is asked.
#[derive(Default)]
struct Server {
    said: Vec<String>,
    asked: u32,
    /// Its time is used up after so many questions in one frame.
    patience: Option<u32>,
}

impl Host for Server {
    fn steps() -> &'static [HostStep<Self>] {
        const {
            &[
                HostStep::act("Say", &["n", "text"], Server::say),
                HostStep::act("Full", &[], |_, _| Act::Dropped),
                HostStep::ask("Number", "out", &["n"], Server::number),
                HostStep::ask_text("Name", "out", &[], |_, _| Text::new("a name")),
            ]
        }
    }

    fn out_of_time(&mut self) -> bool {
        self.patience.is_some_and(|most| self.asked > most)
    }
}

impl Server {
    fn say(&mut self, call: &Call) -> Act {
        self.said.push(format!("{}{}", call.int(0), call.text(1)));
        Act::Done
    }

    fn number(&mut self, call: &Call) -> Value {
        self.asked += 1;
        Value::Int(call.int(0))
    }
}

fn load(text: &str) -> Result<Program<Server>, Vec<echo_script::Problem>> {
    Program::load(text, &Limits::default())
}

/// A program from its parts; the first step begins with the level unless `starts` says something else.
fn program(starts: &str, steps: &str, values: &str, more: &str) -> String {
    let starts = if starts.is_empty() {
        r#"{"on":"start","step":0}"#
    } else {
        starts
    };
    format!(
        r#"{{"program":1,"name":"bad","threads":1024,"starts":[{starts}],"steps":[{steps}],"values":[{values}]{more}}}"#
    )
}

struct Game {
    map: Map<Server>,
    server: Server,
    now: i64,
    most_work: u32,
}

impl Game {
    fn new(texts: &[String], limits: Limits) -> Game {
        let row = |(k, text): (usize, &String)| {
            let program = load(text).unwrap_or_else(|p| panic!("{p:?}"));
            Row::new(Arc::new(program), 100 + k as u64, 200 + k as u64)
        };
        let map = Map::new(texts.iter().enumerate().map(row).collect(), 7, limits).unwrap();
        Game {
            map,
            server: Server::default(),
            now: 0,
            most_work: 0,
        }
    }

    fn one(text: String) -> Game {
        Game::new(&[text], Limits::default())
    }

    fn frame(&mut self) -> Option<End> {
        self.now += TICK;
        self.server.asked = 0;
        let end = self.map.frame(self.now, &mut self.server);
        self.most_work = self.most_work.max(self.map.work());
        assert!(
            self.map.work() <= MOST_WORK,
            "{} units in one frame",
            self.map.work()
        );
        end
    }

    /// Frames until the match ends, at most `most`.
    fn play(&mut self, most: usize) -> Option<(usize, End)> {
        (1..=most).find_map(|n| self.frame().map(|end| (n, end)))
    }
}

/// Fails instead of hanging. The stack is a quarter of what a small server thread has.
fn on_small_stack(seconds: u64, test: impl FnOnce() + Send + 'static) {
    let (done, wait) = mpsc::channel();
    let run = move || {
        test();
        let _ = done.send(());
    };
    std::thread::Builder::new()
        .stack_size(256 << 10)
        .spawn(run)
        .unwrap();
    assert_eq!(
        wait.recv_timeout(Duration::from_secs(seconds)),
        Ok(()),
        "it failed or never came back"
    );
}

#[test]
fn broken_files_are_refused_with_the_right_code() {
    use ProblemKind::{BadScript, NeedsStep, NotJson, TooBig};
    let step = |s: &str| program("", s, "", "");
    let value = |v: &str| program("", r#"{"id":"1","do":"End"}"#, v, "");
    let start = |s: &str| program(s, r#"{"id":"1","do":"End"}"#, "", "");
    let input = |i: &str| step(&format!(r#"{{"id":"1","do":"Say","in":{{"n":{i}}}}}"#));
    let many = |n: usize, row: &str| vec![row; n].join(",");
    let cases = [
        ("nothing", String::new(), NotJson),
        (
            "a key twice",
            r#"{"program":1,"program":1}"#.into(),
            NotJson,
        ),
        (
            "a key twice, once escaped",
            r#"{"program":1,"\u0070rogram":1}"#.into(),
            NotJson,
        ),
        ("too deep", "[".repeat(900_000), TooBig),
        (
            "too many parts",
            format!("[{}]", many(250_001, "0")),
            TooBig,
        ),
        ("too long", format!("\"{}\"", "a".repeat(1 << 20)), TooBig),
        ("a list instead of a program", "[1,2]".into(), BadScript),
        (
            "steps that are a number",
            r#"{"program":1,"steps":5}"#.into(),
            BadScript,
        ),
        ("a step that is a text", step(r#""End""#), BadScript),
        (
            "exits that are an object",
            step(r#"{"id":"1","do":"End","next":{}}"#),
            BadScript,
        ),
        (
            "inputs that are a list",
            step(r#"{"id":"1","do":"Say","in":[1]}"#),
            BadScript,
        ),
        (
            "operator inputs that are a list",
            value(r#"["op","Not",[1]]"#),
            BadScript,
        ),
        ("too many steps", step(&many(16_385, "{}")), TooBig),
        ("no thread", r#"{"program":1,"threads":0}"#.into(), TooBig),
        (
            "a thread too many",
            r#"{"program":1,"threads":1025}"#.into(),
            TooBig,
        ),
        (
            "less than no thread",
            r#"{"program":1,"threads":-1}"#.into(),
            TooBig,
        ),
        (
            "endlessly many threads",
            r#"{"program":1,"threads":1e300}"#.into(),
            TooBig,
        ),
        (
            "a jump past the end",
            step(r#"{"id":"1","do":"End","next":[1]}"#),
            BadScript,
        ),
        (
            "a jump to -2",
            step(r#"{"id":"1","do":"End","next":[-2]}"#),
            BadScript,
        ),
        (
            "a jump to one and a half",
            step(r#"{"id":"1","do":"End","next":[0.5]}"#),
            BadScript,
        ),
        (
            "two steps with one id",
            step(r#"{"id":"1","do":"End"},{"id":"1","do":"End"}"#),
            BadScript,
        ),
        (
            "a value that uses itself",
            value(r#"["op","Not",{"value":{"x":0}}]"#),
            BadScript,
        ),
        (
            "a circle of values",
            value(r#"["lane",1,0],["lane",0,0]"#),
            BadScript,
        ),
        ("no such variable", value(r#"["var",0]"#), BadScript),
        (
            "input 13 of a function",
            value(r#"["param",12]"#),
            BadScript,
        ),
        (
            "number 5 of a vector",
            value(r#"["param",0],["lane",0,4]"#),
            BadScript,
        ),
        (
            "the result of no call",
            value(r#"["out","1",0]"#),
            BadScript,
        ),
        (
            "no such operator",
            value(r#"["op","Explode",{}]"#),
            BadScript,
        ),
        (
            "no such input of an operator",
            value(r#"["op","Not",{"b":{"i":1}}]"#),
            BadScript,
        ),
        (
            "no such function",
            step(r#"{"id":"1","do":"CallFunction","fn":0}"#),
            BadScript,
        ),
        (
            "a shuffle with 31 exits",
            step(&format!(
                r#"{{"id":"1","do":"Shuffle","next":[{}]}}"#,
                many(31, "0")
            )),
            BadScript,
        ),
        (
            "a clip of more than an hour",
            step(r#"{"id":"1","do":"PlayTimeline","clips":[[0,3600001,0]]}"#),
            BadScript,
        ),
        (
            "a text of 64 bytes",
            input(&format!(r#"{{"t":"{}"}}"#, "a".repeat(64))),
            BadScript,
        ),
        (
            "an integer past 32 bits",
            input(r#"{"i":2147483648}"#),
            BadScript,
        ),
        ("a real past 32 bits", input(r#"{"r":1e39}"#), BadScript),
        ("a text for a number", input(r#"{"i":"5"}"#), BadScript),
        (
            "two kinds in one input",
            input(r#"{"i":5,"r":5}"#),
            BadScript,
        ),
        (
            "a start that leads nowhere",
            start(r#"{"on":"start","step":-1}"#),
            BadScript,
        ),
        (
            "a limit that is a flag",
            start(r#"{"on":"event","event":"1","step":0,"limit":{"b":true}}"#),
            BadScript,
        ),
        (
            "once that is a number",
            start(r#"{"on":"event","event":"1","step":0,"once":{"i":1}}"#),
            BadScript,
        ),
        (
            "a step the server lacks",
            step(r#"{"id":"1","do":"Fly"}"#),
            NeedsStep,
        ),
        (
            "an input the server doesn't know",
            step(r#"{"id":"1","do":"Say","in":{"loud":{"b":true}}}"#),
            NeedsStep,
        ),
    ];
    for (what, text, kind) in cases {
        match load(&text) {
            Ok(_) => panic!("{what}: loaded"),
            Err(problems) => assert_eq!(problems[0].kind, kind, "{what}: {}", problems[0]),
        }
    }
    assert!(load(&input(&format!(r#"{{"t":"{}"}}"#, "a".repeat(63)))).is_ok());
}

#[test]
fn a_file_cut_anywhere_is_refused() {
    let whole = include_str!("../examples/king_of_the_hill.json").trim_end();
    for end in (0..whole.len()).filter(|n| whole.is_char_boundary(*n)) {
        assert!(
            matches!(&Program::<Server>::load(&whole[..end], &Limits::default()), Err(p) if p[0].kind == ProblemKind::NotJson)
        );
    }
}

#[test]
fn all_missing_steps_are_named_at_once_but_never_endlessly() {
    let steps = |n: usize| {
        (0..n)
            .map(|k| format!(r#"{{"id":"{k}","do":"Fly{k}"}}"#))
            .collect::<Vec<_>>()
            .join(",")
    };
    let problems = load(&program("", &steps(300), "", "")).err().unwrap();
    assert_eq!(problems.len(), 1);
    assert!(
        problems[0].text.contains("Fly0 (step 0)")
            && problems[0].text.contains("Fly299 (step 299)")
    );
    let problems = load(&program("", &steps(16_000), "", "")).err().unwrap();
    assert!(problems[0].text.len() < 100_000 && problems[0].text.ends_with("and more"));

    let trying = Limits {
        allow_missing_steps: true,
        ..Limits::default()
    };
    let loaded = Program::<Server>::load(&program("", &steps(3), "", ""), &trying)
        .unwrap_or_else(|p| panic!("{p:?}"));
    assert_eq!(loaded.missing_steps().len(), 3);
}

/// The load once looked through all keys of the file for each value: 2.5 billion comparisons.
#[test]
fn many_unknown_keys_dont_make_loading_slow() {
    on_small_stack(4, || {
        let junk: Vec<String> = (0..70_000).map(|k| format!(r#""{k:x}":0"#)).collect();
        let values = vec![r#"["param",0]"#; 32_768].join(",");
        let text = format!(r#"{{{},"program":1,"values":[{values}]}}"#, junk.join(","));
        assert!(text.len() < 1 << 20 && load(&text).is_ok());
    });
}

#[test]
fn an_endless_script_is_stopped_and_named() {
    on_small_stack(60, || {
        let ring = program(
            "",
            r#"{"id":"left","do":"Toggle","next":[1,1]},{"id":"right","do":"Toggle","next":[0,0]}"#,
            "",
            "",
        );
        let mut game = Game::one(ring);
        assert_eq!(game.play(20), Some((10, End::Script(0))));
        assert!(game.most_work <= 20_001);
        assert!(
            game.map
                .fault(0)
                .unwrap()
                .contains("too much work in one frame, at step")
        );
        // Loops, calls, forks and events to itself, each without an end.
        for (steps, more) in [
            (
                r#"{"id":"1","do":"ForLoop","in":{"count":{"i":2147483647}},"next":[1,-1]},{"id":"2","do":"End"}"#,
                "",
            ),
            (
                r#"{"id":"1","do":"CallFunction","fn":0,"next":[0]},{"id":"2","do":"End"}"#,
                r#","functions":[{"step":1}]"#,
            ),
            (r#"{"id":"1","do":"Fork","next":[0,0]}"#, ""),
            (
                r#"{"id":"1","do":"SendEvent","in":{"event":{"s":"00000000000000e1"}},"next":[0]},{"id":"2","do":"End"}"#,
                "",
            ),
        ] {
            let starts =
                r#"{"on":"start","step":0},{"on":"event","event":"00000000000000e1","step":1}"#;
            let starts = if steps.contains("SendEvent") {
                starts
            } else {
                ""
            };
            assert_eq!(
                Game::one(program(starts, steps, "", more)).play(20),
                Some((10, End::Script(0))),
                "{steps}"
            );
        }
    });
}

#[test]
fn a_script_the_map_can_do_without_is_stopped_alone() {
    let endless = program(
        "",
        r#"{"id":"1","do":"WaitAFrameNode","next":[1]},{"id":"2","do":"Toggle","next":[1,1]}"#,
        "",
        r#","functions":[{"hash":"f1","step":0}]"#,
    );
    let caller = r#"{"id":"1","do":"CallExternalFunction","in":{"actor":{"a":"64"},"function":{"s":"f1"}},"next":[1]},{"id":"2","do":"Say","in":{"n":{"i":1}}}"#;
    let row = |text: &str, actor| {
        Row::new(
            Arc::new(load(text).unwrap_or_else(|p| panic!("{p:?}"))),
            actor,
            1,
        )
    };
    let rows = vec![
        row(&endless, 100).optional(),
        row(&program("", caller, "", ""), 101),
    ];
    let mut game = Game::one(program("", "", "", "").replace(r#"{"on":"start","step":0}"#, ""));
    game.map = Map::new(rows, 7, Limits::default()).unwrap();
    assert_eq!(game.play(60), None);
    assert_eq!(
        game.server.said,
        ["1"],
        "who waits for a stopped script goes on"
    );
    assert_eq!(game.map.work(), 0);
}

/// Every value here uses the one before it twice.
#[test]
fn a_value_used_twice_is_worked_out_once() {
    on_small_stack(20, || {
        let mut values = vec![r#"["ask","Number","out",{"n":{"i":1}}]"#.to_string()];
        values.extend(
            (0..63).map(|k| format!(r#"["op","AddIntegers",{{"a":{{"x":{k}}},"b":{{"x":{k}}}}}]"#)),
        );
        let mut game = Game::one(program(
            "",
            r#"{"id":"1","do":"Say","in":{"n":{"x":30}}}"#,
            &values.join(","),
            "",
        ));
        assert_eq!(game.frame(), None);
        assert_eq!(
            (game.server.said[0].as_str(), game.server.asked),
            ("1073741824", 1)
        );
    });
}

/// The deepest value inside the deepest loops, in a debug build, on 256 KB.
#[test]
fn the_deepest_nesting_fits_a_small_stack() {
    on_small_stack(60, || {
        let name = r#"["ask","Name","out",{}]"#.to_string();
        let join =
            |k: usize| format!(r#"["op","ConcatenateText",{{"a":{{"x":{k}}},"b":{{"x":0}}}}]"#);
        let values = |n: usize| {
            std::iter::once(name.clone())
                .chain((0..n).map(join))
                .collect::<Vec<_>>()
                .join(",")
        };
        let loops = (1..=63).map(|k| format!(r#"{{"id":"w{k}","do":"While","next":[{}]}}"#, k + 1));
        let mut steps =
            vec![r#"{"id":"c","do":"CallFunction","fn":0,"in":{"p0":{"t":"abc"}}}"#.to_string()];
        steps.extend(loops);
        steps.push(r#"{"id":"s","do":"Say","in":{"text":{"x":63}},"next":[]}"#.into());
        let text = |n| {
            program(
                "",
                &steps.join(","),
                &values(n),
                r#","functions":[{"step":1}]"#,
            )
        };
        let mut game = Game::one(text(63));
        assert_eq!(game.play(20), None);
        assert_eq!(game.server.said[0].len(), 1 + 63);
        assert_eq!(
            load(&text(64)).err().unwrap()[0].kind,
            ProblemKind::BadScript,
            "65 values, one behind the other"
        );
    });
}

#[test]
fn a_function_that_calls_itself_stops_at_64() {
    on_small_stack(20, || {
        let steps = r#"{"id":"1","do":"Say","next":[1]},{"id":"2","do":"CallFunction","fn":0}"#;
        let limits = Limits {
            longest_match_us: 1_000_000,
            ..Limits::default()
        };
        let mut game = Game::new(
            &[program("", steps, "", r#","functions":[{"step":0}]"#)],
            limits,
        );
        // It stands still from there on and never does too much; so the longest match ends it.
        assert!(matches!(game.play(200), Some((122, End::TooLong))));
        assert_eq!(game.server.said.len(), 65);
    });
}

/// The server's clock is up after 100 questions.
#[test]
fn the_servers_clock_stops_loops_and_single_steps() {
    let clip = |values: usize| {
        let mut rows = vec![r#"["ask","Number","out",{"n":{"i":1}}]"#.to_string(); values];
        rows.extend((0..values - 1).map(|k| {
            format!(
                r#"["op","AddIntegers",{{"a":{{"x":{}}},"b":{{"x":{}}}}}]"#,
                2 * k,
                2 * k + 1
            )
        }));
        rows.join(",")
    };
    let ring = program(
        "",
        r#"{"id":"1","do":"Branch","in":{"condition":{"x":0}},"next":[0,0]}"#,
        r#"["ask","Number","out",{}]"#,
        "",
    );
    // One step that asks 1,024 questions.
    let wide = program(
        "",
        r#"{"id":"1","do":"Say","in":{"n":{"x":2046}}}"#,
        &clip(1024),
        "",
    );
    for text in [ring, wide] {
        let limits = Limits {
            late_frames: 5,
            ..Limits::default()
        };
        let mut game = Game::new(std::slice::from_ref(&text), limits);
        game.server.patience = Some(100);
        assert_eq!(game.play(20), Some((5, End::TooSlow(0))));
        assert!(
            game.server.asked <= 100 + 64,
            "{} questions",
            game.server.asked
        );
        assert_eq!(
            (game.map.fault(0), game.server.said.len()),
            (None, 0),
            "being late is no fault"
        );
    }
}

#[test]
fn an_event_reaches_all_its_listeners_even_when_time_runs_out() {
    let start = r#"{"on":"event","event":"00000000000000e1","step":0,"shouldexecute":{"x":0}}"#;
    let mut game = Game::one(program(
        &vec![start; 200].join(","),
        r#"{"id":"1","do":"Say"}"#,
        r#"["ask","Number","out",{"n":{"i":1}}]"#,
        "",
    ));
    game.frame();
    game.server.patience = Some(100);
    game.map.event(Event::new(E1, 1));
    game.play(3);
    game.server.patience = None;
    game.play(3);
    assert_eq!(game.server.said.len(), 200);
}

/// A step the server drops is a fault, so a script can't use up the server's own limits for ever.
#[test]
fn steps_the_server_drops_stop_the_script() {
    let mut game = Game::one(program(
        "",
        r#"{"id":"1","do":"Full","next":[1]},{"id":"2","do":"WaitAFrameNode","next":[0]}"#,
        "",
        "",
    ));
    assert_eq!(game.play(20), Some((10, End::Script(0))));
}

#[test]
fn players_cant_stop_a_script_by_sending_much() {
    let starts = r#"{"on":"start","step":0},{"on":"event","event":"00000000000000e1","step":2}"#;
    let steps = r#"{"id":"1","do":"DelayNode","in":{"time":{"r":0.5}},"next":[1]},{"id":"2","do":"Say","next":[0]},{"id":"3","do":"End"}"#;
    // 1,000 starts that never fit make every event dear.
    let picky =
        r#",{"on":"event","event":"00000000000000e1","step":2,"actor":{"a":"5"}}"#.repeat(1000);
    let mut game = Game::one(program(&format!("{starts}{picky}"), steps, "", ""));
    for _ in 0..600 {
        (0..2000).for_each(|_| game.map.player_event(Event::new(E1, 1)));
        assert_eq!(game.frame(), None);
    }
    assert_eq!((game.server.said.len(), game.map.fault(0)), (9, None));
    assert!(game.most_work < 7000);
    let dropped = game.map.dropped_events();
    (0..2000).for_each(|_| game.map.player_event(Event::new(E1, 1)));
    assert!(
        game.map.dropped_events() - dropped >= 2000 - 256,
        "only 256 wait"
    );
}

/// 128 scripts send each other as many events and calls as they can.
#[test]
fn a_flood_between_scripts_ends_the_match() {
    on_small_stack(60, || {
        let starts =
            r#"{"on":"start","step":0},{"on":"event","event":"00000000000000e1","step":1}"#;
        let events = r#"{"id":"1","do":"SendEventGlobalNode","in":{"name":{"s":"00000000000000e1"}},"next":[0]},{"id":"2","do":"End"}"#;
        let calls = r#"{"id":"1","do":"Fork","next":[1,0]},{"id":"2","do":"CallExternalFunction","in":{"function":{"s":"f1"}},"next":[1]},{"id":"3","do":"End"}"#;
        let flood =
            |text: String| Game::new(&vec![text.replace("1024", "64"); 128], Limits::default());
        assert!(matches!(
            flood(program(starts, events, "", "")).play(200),
            Some((_, End::Script(_)))
        ));
        // Whether this one ends the match doesn't matter: `frame` looks at the work.
        flood(program(
            "",
            calls,
            "",
            r#","functions":[{"hash":"f1","step":2}]"#,
        ))
        .play(100);

        let starts = vec![r#"{"on":"start","step":0}"#; 40].join(",");
        let call = r#"{"id":"1","do":"CallExternalFunction","in":{"function":{"s":"f1"}}},{"id":"2","do":"Say"}"#;
        let mut alone = Game::one(program(
            &starts,
            call,
            "",
            r#","functions":[{"hash":"f1","step":1}]"#,
        ));
        alone.play(2);
        assert_eq!(alone.server.said.len(), 16, "calls out in one frame");
        let mut nobody_listens = Game::one(program("", events, "", ""));
        nobody_listens.frame();
        assert!(nobody_listens.map.dropped_events() > 0);
    });
}

/// 4,000 values of 9 units and their sum: twice what a script may do, for one step.
fn huge_value() -> String {
    let n = 4000;
    let mut rows = vec![r#"["op","inttosymbol",{}]"#.to_string(); n];
    rows.extend((0..n - 1).map(|k| {
        format!(
            r#"["op","AddIntegers",{{"a":{{"x":{}}},"b":{{"x":{}}}}}]"#,
            2 * k,
            2 * k + 1
        )
    }));
    let step = format!(
        r#"{{"id":"1","do":"Say","in":{{"n":{{"x":{}}}}}}}"#,
        2 * n - 2
    );
    program("", &step, &rows.join(","), "")
}

#[test]
fn one_huge_value_is_cut_off_without_a_clock() {
    let mut game = Game::one(huge_value());
    assert_eq!(game.play(20), Some((10, End::Script(0))));
    assert!(game.most_work <= 20_010 && game.server.said.is_empty());
}

/// cargo test --release --test hostile -- --ignored --nocapture
#[test]
#[ignore = "measures, checks nothing"]
fn what_the_worst_maps_cost() {
    let global = r#"{"id":"1","do":"SendEventGlobalNode","in":{"name":{"s":"00000000000000e1"}},"next":[0]},{"id":"2","do":"End"}"#;
    let calls = r#"{"id":"1","do":"Fork","next":[1,0]},{"id":"2","do":"CallExternalFunction","in":{"function":{"s":"f1"}},"next":[1]},{"id":"3","do":"End"}"#;
    let hears = r#"{"on":"start","step":0},{"on":"event","event":"00000000000000e1","step":1}"#;
    let waits = r#"{"id":"1","do":"WaitUntil","in":{"condition":{"b":false}}}"#;
    let picky =
        vec![r#"{"on":"event","event":"00000000000000e1","step":0,"actor":{"a":"5"}}"#; 1024]
            .join(",");
    let few = |text: String| text.replace(r#""threads":1024"#, r#""threads":8"#);
    let cases = [
        (
            "one endless ring",
            vec![program(
                "",
                r#"{"id":"1","do":"Toggle","next":[0,0]}"#,
                "",
                "",
            )],
        ),
        (
            "endless rings",
            vec![program("", r#"{"id":"1","do":"Toggle","next":[0,0]}"#, "", ""); 16],
        ),
        ("huge values", vec![huge_value(); 16]),
        (
            "forks",
            vec![program("", r#"{"id":"1","do":"Fork","next":[0,0]}"#, "", ""); 16],
        ),
        (
            "events to 128 scripts",
            vec![few(program(hears, global, "", "")); 128],
        ),
        (
            "events to 1,024 scripts",
            vec![few(program(hears, global, "", "")); 1024],
        ),
        (
            "calls between 128 scripts",
            vec![
                program("", calls, "", r#","functions":[{"hash":"f1","step":2}]"#)
                    .replace("1024", "64");
                128
            ],
        ),
        (
            "256 events, 1,024 starts, 16 scripts",
            vec![program(&picky, waits, "", ""); 16],
        ),
    ];
    for (what, texts) in cases {
        let mut game = Game::new(&texts, Limits::default());
        let mut times = Vec::new();
        for _ in 0..200 {
            (0..256).for_each(|_| game.map.event(Event::new(E1, 1)));
            let began = std::time::Instant::now();
            let end = game.frame();
            times.push(began.elapsed().as_secs_f64() * 1e3);
            if end.is_some() {
                break;
            }
        }
        let frames = times.len();
        times.sort_by(f64::total_cmp);
        println!(
            "{what}: {frames} frames, middle {:.2} ms, slowest {:.2} ms",
            times[frames / 2],
            times[frames - 1]
        );
    }
}

#[test]
fn memory_is_counted_before_it_is_taken() {
    let names_only = |text: String| text.replace(r#""threads":1024"#, r#""threads":1"#);
    let functions: Vec<String> = (0..1000)
        .map(|k| format!(r#"{{"hash":"{:x}","step":-1}}"#, k + 1))
        .collect();
    let text = program(
        "",
        r#"{"id":"1","do":"End"}"#,
        "",
        &format!(r#","functions":[{}]"#, functions.join(",")),
    );
    let light = Arc::new(load(&names_only(text)).unwrap_or_else(|p| panic!("{p:?}")));
    let rows = (0..1000).map(|k| Row::new(light.clone(), k, 1)).collect();
    assert_eq!(
        Map::new(rows, 1, Limits::default()).err().unwrap().kind,
        ProblemKind::TooBig
    );

    let steps: Vec<String> = (0..16_000)
        .map(|k| format!(r#"{{"id":"{k}","do":"CallFunction","fn":0}}"#))
        .collect();
    let calls = program("", &steps.join(","), "", r#","functions":[{"step":-1}]"#);
    assert_eq!(load(&calls).err().unwrap()[0].kind, ProblemKind::TooBig);

    // Names by which scripts find each other fill the memory too, though a script holds none of them.
    let functions: Vec<String> = (0..1000)
        .map(|k| {
            format!(
                r#"{{"hash":"{:x}","alias":"{:x}","step":-1}}"#,
                k + 1,
                k + 2000
            )
        })
        .collect();
    let names = program(
        "",
        r#"{"id":"1","do":"End"}"#,
        "",
        &format!(r#","functions":[{}]"#, functions.join(",")),
    );
    let named = Arc::new(load(&names).unwrap_or_else(|p| panic!("{p:?}")));
    let rows = |n: usize| {
        (0..n)
            .map(|k| Row::new(named.clone(), k as u64, 1))
            .collect()
    };
    assert!(Map::new(rows(10), 1, Limits::default()).is_ok());
    assert_eq!(
        Map::new(rows(1000), 1, Limits::default())
            .err()
            .unwrap()
            .kind,
        ProblemKind::TooBig
    );
    let small = Arc::new(
        load(&program("", r#"{"id":"1","do":"End"}"#, "", "").replace("1024", "1"))
            .unwrap_or_else(|p| panic!("{p:?}")),
    );
    let too_many = (0..1025).map(|k| Row::new(small.clone(), k, 1)).collect();
    assert_eq!(
        Map::new(too_many, 1, Limits::default()).err().unwrap().kind,
        ProblemKind::TooBig
    );
}

#[test]
fn a_text_from_another_script_is_a_copy() {
    let owner = program(
        "",
        r#"{"id":"1","do":"CallExternalFunction","in":{"actor":{"a":"65"},"function":{"s":"f1"},"wait":{"b":false},"p0":{"x":0}},"next":[1]},{"id":"2","do":"SetVariable","var":0,"in":{"value":{"t":"new"}}}"#,
        r#"["var",0]"#,
        r#","vars":[{"name":"t","type":"string","start":"old"}]"#,
    );
    let other = program(
        r#"{"on":"start","step":2}"#,
        r#"{"id":"1","do":"DelayNode","in":{"time":{"r":1.0}},"next":[1]},{"id":"2","do":"Say","in":{"text":{"x":0}}},{"id":"3","do":"End"}"#,
        r#"["param",0]"#,
        r#","functions":[{"hash":"f1","step":0,"params":["string"]}]"#,
    );
    let mut game = Game::new(&[owner, other], Limits::default());
    game.play(200);
    assert_eq!(game.server.said, ["0old"]);
    assert_eq!(game.map.text(0, "t").as_str(), "new");
}

/// As in the game: the second thread sees the function's inputs, but its loop number is 0; and the loop waits for it.
#[test]
fn a_fork_in_a_loop_in_a_function_keeps_the_inputs() {
    let steps = r#"{"id":"1","do":"CallFunction","fn":0,"in":{"p0":{"i":7}},"next":[6]},
        {"id":"2","do":"ForLoop","in":{"count":{"i":2}},"next":[2,-1]},
        {"id":"3","do":"Fork","next":[3,4]},
        {"id":"4","do":"Say","in":{"n":{"x":2}}},
        {"id":"5","do":"DelayNode","in":{"time":{"r":0.1}},"next":[5]},
        {"id":"6","do":"Say","in":{"n":{"x":2}}},
        {"id":"7","do":"Say","in":{"n":{"i":99}}}"#;
    let input_and_round =
        r#"["param",0],["op","ForLoopIndex",{}],["op","AddIntegers",{"a":{"x":0},"b":{"x":1}}]"#;
    let mut game = Game::one(program(
        "",
        steps,
        input_and_round,
        r#","functions":[{"step":1,"params":["int"]}]"#,
    ));
    game.play(60);
    assert_eq!(game.server.said, ["7", "7", "8", "7", "99"]);
}

/// All read from the C++ our editor makes of the game's scripts.
#[test]
fn starts_listen_to_whom_the_game_lets_them() {
    let start =
        |more: &str| format!(r#"{{"on":"event","event":"00000000000000e1","step":0{more}}}"#);
    let heard = |more: &str, events: &[Event]| {
        let steps = r#"{"id":"1","do":"Fork","next":[1,2]},{"id":"2","do":"Say","next":[2]},{"id":"3","do":"WaitAFrameNode"}"#;
        let vars = r#","vars":[{"name":"unset","type":"actor","start":"ffffffffffffffff"},{"name":"zero","type":"actor"}]"#;
        let mut game = Game::one(program(&start(more), steps, r#"["var",0],["var",1]"#, vars));
        game.frame();
        for event in events {
            game.map.event(*event);
            game.play(4);
        }
        game.server.said.len()
    };
    let [five, six, nobody] = [5, 6, Event::NOBODY].map(|who| Event::new(E1, who));
    let events = [five, six, nobody, Event { module: 9, ..five }];
    assert_eq!(heard("", &events), 4);
    assert_eq!(heard(r#","actor":{"a":"5"}"#, &events), 2);
    assert_eq!(
        heard(r#","actor":{"x":0}"#, &events),
        1,
        "a variable that isn't set is about nobody, not about anybody"
    );
    assert_eq!(heard(r#","actor":{"x":1}"#, &events), 0);
    assert_eq!(heard(r#","component":{"s":"9"}"#, &events), 1);
    assert_eq!(
        heard(r#","actor":{"a":"6"},"component":{"s":"9"}"#, &events),
        0
    );
    assert_eq!(heard(r#","limit":{"i":0}"#, &events), 0);
    assert_eq!(
        heard(r#","limit":{"i":2}"#, &events),
        4,
        "ended threads don't count"
    );
    assert_eq!(
        heard(r#","limit":{"i":2},"once":{"b":true}"#, &events),
        2,
        "ended threads count, forks never do"
    );
}
