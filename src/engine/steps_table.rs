//! What script steps answer, one row for each case. The answers are those of the game's own server, not this one's.

use echo_script::{Event, Program, Row, Value};
use serde_json::{Value as Json, json};

use super::steps_players::tests::{actor, match_with, play, program, run};
use super::*;

#[derive(Debug)]
pub enum Is {
    I(i32),
    R(f32),
    B(bool),
    /// A name, an object or a user.
    S(u64),
    T(&'static str),
}
use Is::*;

const NONAME: u64 = u64::MAX;
const NO_USER: u64 = 0xffff_ffff;
const NO_TEAM: i32 = 0xffff;
const YES: Is = B(true);
const NO: Is = B(false);

type Asked<'a> = (&'a str, &'a str, &'a str, Is);

/// `name:value ...`; a value is `i7`, `r0.5`, `b1`, `s=name`, `x1f` (a name's or a user's number), `@2` (the player in
/// that slot) or `t=text`.
fn inputs(list: &str) -> String {
    let one = |word: &str| {
        let (name, value) = word.split_once(':').unwrap();
        let (kind, rest) = value.split_at(1);
        let name_of = |s: u64| json!({"s": format!("{s:016x}")});
        let value: Json = match kind {
            "i" => json!({"i": rest.parse::<i32>().unwrap()}),
            "r" => json!({"r": rest.parse::<f32>().unwrap()}),
            "b" => json!({"b": rest == "1"}),
            "s" => name_of(symbol(&rest[1..])),
            "x" => name_of(u64::from_str_radix(rest, 16).unwrap()),
            "@" => name_of(actor(rest.parse().unwrap())),
            "t" => json!({"t": &rest[1..]}),
            _ => panic!("{word}"),
        };
        (name.to_owned(), value)
    };
    Json::Object(list.split_whitespace().map(one).collect()).to_string()
}

fn ask(s: &mut Session, (step, output, list, is): &Asked<'_>) -> Option<String> {
    let ty = match is {
        I(_) => "int",
        R(_) => "real",
        B(_) => "flag",
        S(_) => "symbol",
        T(_) => "string",
    };
    let vars = format!(r#"{{"name": "v", "type": "{ty}", "hash": "0000000000000001"}}"#);
    let set = r#"{"id": "1", "do": "SetVariable", "var": 0, "in": {"value": {"x": 0}}, "next": []}"#;
    let map = play(s, &program(&vars, set, &format!(r#"["ask", "{step}", "{output}", {}]"#, inputs(list)), vec![step]));
    let got = map.variable(0, "v");
    let right = match (is, got) {
        (T(text), _) => map.text(0, "v").as_str() == *text,
        (I(n), Value::Int(m)) => *n == m,
        (R(x), Value::Real(y)) => (x - y).abs() < 1e-4,
        (B(b), Value::Flag(c)) => *b == c,
        (S(a), Value::Symbol(b)) => *a == b,
        _ => false,
    };
    (!right).then(|| format!("{step}.{output}({list}): {:?} {got:?}, not {is:?}", map.text(0, "v").as_str()))
}

/// Blue in slot 0, orange in 2 and 5, a spectator in 6.
fn scene() -> Session {
    let mut s = match_with(&[(0, TEAM_BLUE), (2, TEAM_ORANGE), (5, TEAM_ORANGE), (6, TEAM_SPECTATOR)]);
    let five = s.slot_addr[5].unwrap();
    s.peers.get_mut(&five).unwrap().cstats.kills = 3;
    s
}

fn check(rows: &[Asked]) {
    check_in(&mut scene(), rows);
}

pub fn check_in(s: &mut Session, rows: &[Asked]) {
    let wrong: Vec<String> = rows.iter().filter_map(|row| ask(s, row)).collect();
    assert!(wrong.is_empty(), "{} of {} wrong:\n{}", wrong.len(), rows.len(), wrong.join("\n"));
}

#[test]
fn players_teams_and_the_match() {
    check(&[
        ("R15NetTeamsExpression", "team0", "", I(0)),
        ("R15NetTeamsExpression", "team1", "", I(1)),
        ("R15NetTeamsExpression", "team2", "", I(2)),
        ("R15NetTeamsExpression", "team3", "", I(3)),
        ("R15NetTeamsExpression", "team4", "", I(4)),
        ("R15NetAlignmentsExpression", "alignment0", "", I(0)),
        ("R15NetAlignmentsExpression", "alignment1", "", I(1)),
        ("R15NetAlignmentsExpression", "alignment2", "", I(NO_TEAM)),
        ("R15NetTeamAlignmentExpression", "output", "teamidx:i0", I(0)),
        ("R15NetTeamAlignmentExpression", "output", "teamidx:i1", I(1)),
        ("R15NetTeamAlignmentExpression", "output", "teamidx:i2", I(NO_TEAM)),
        ("R15NetTeamAlignmentExpression", "output", "teamidx:i-1", I(NO_TEAM)),
        ("R15NetTeamByAlignmentExpression", "output", "alignment:i0", I(0)),
        ("R15NetTeamByAlignmentExpression", "output", "alignment:i1", I(1)),
        ("R15NetTeamByAlignmentExpression", "output", "alignment:i65535", I(NO_TEAM)),
        ("R15NetTeamCountExpression", "teamcount", "teamid:i0", I(1)),
        ("R15NetTeamCountExpression", "teamcount", "teamid:i1", I(2)),
        ("R15NetTeamCountExpression", "teamcount", "teamid:i2", I(1)),
        ("R15NetTeamCountExpression", "teamcount", "teamid:i9", I(0)),
        ("R15NetTeamCountExpression", "teamcount", "teamid:i-1", I(0)),
        ("R15NetTeamExpression", "teamname", "teamid:i0", T("BLUE TEAM")),
        ("R15NetTeamExpression", "teamname", "teamid:i1", T("ORANGE TEAM")),
        ("R15NetTeamExpression", "teamname", "teamid:i2", T("")),
        ("R15NetTeamExpression", "teamcount", "teamid:i1", I(2)),
        ("R15NetTeamExpression", "teamalignment", "teamid:i1", I(1)),
        ("R15NetTeamExpression", "teamalignment", "teamid:i4", I(NO_TEAM)),
        ("R15NetUserSlotToUserIdExpression", "userid", "userslot:i2", S(2)),
        ("R15NetUserSlotToUserIdExpression", "userid", "userslot:i3", S(NO_USER)),
        ("R15NetUserSlotToUserIdExpression", "userid", "userslot:i16", S(NO_USER)),
        ("R15NetUserSlotToUserIdExpression", "userid", "userslot:i-1", S(NO_USER)),
        ("R15NetUserPeerExpression", "peer", "userid:x5", S(actor(5))),
        ("R15NetUserPeerExpression", "peer", "userid:x9", S(NONAME)),
        ("R15NetIsLobbyMemberExpression", "output", "xplatformid:x2", YES),
        ("R15NetIsLobbyMemberExpression", "output", "xplatformid:x9", NO),
        ("R15NetIsLobbyMemberExpression", "userid", "xplatformid:x2", S(2)),
        ("R15NetIsLobbyMemberExpression", "userid", "xplatformid:x9", S(NO_USER)),
        ("R15NetUserPlatformExpression", "platform", "xplatformid:x2", I(4)),
        ("R15NetUserPlatformExpression", "platform", "xplatformid:x9", I(0)),
        ("R15NetUserPlatformsExpression", "unknown", "platform:i0", YES),
        ("R15NetUserPlatformsExpression", "unknown", "platform:i1", NO),
        ("R15NetUserPlatformsExpression", "steam", "platform:i1", YES),
        ("R15NetUserPlatformsExpression", "steam", "platform:i-1", NO),
        ("R15NetUserPlatformsExpression", "playstation", "platform:i2", YES),
        ("R15NetUserPlatformsExpression", "xbox", "platform:i3", YES),
        ("R15NetUserPlatformsExpression", "oculus", "platform:i4", YES),
        ("R15NetUserPlatformsExpression", "oculus", "platform:i5", YES),
        ("R15NetUserPlatformsExpression", "oculus", "platform:i6", NO),
        ("R15NetUserPlatformsExpression", "bot", "platform:i6", YES),
        ("R15NetUserPlatformsExpression", "demo", "platform:i7", YES),
        ("R15NetActorLookupExpression", "output", "actor:@2 remoteuser:b1", YES),
        ("R15NetActorLookupExpression", "output", "actor:@2 anyuser:b1", YES),
        ("R15NetActorLookupExpression", "output", "actor:@2 bot:b1", NO),
        ("R15NetActorLookupExpression", "output", "actor:@2 localplayer:b1", NO),
        ("R15NetActorLookupExpression", "output", "actor:@2 localbot:b1", NO),
        ("R15NetActorLookupExpression", "output", "actor:@2", NO),
        ("R15NetActorLookupExpression", "output", "actor:@9 anyuser:b1", NO),
        ("R15NetActorLookupExpression", "output", "actor:x123 anyuser:b1", NO),
        ("R15NetLoggedInUserExpression", "userid", "", S(NO_USER)),
        ("R15NetLoggedInUserExpression", "bodytype", "", S(symbol("arena"))),
        ("R15NetMatchExpression", "gametype", "", S(symbol("echo_arena"))),
        ("R15NetMatchExpression", "levelname", "", S(msg::LEVEL_ARENA)),
        ("R15NetLobbyExpression", "status", "", I(11)),
        ("R15NetLobbyExpression", "mmgametype", "", S(symbol("echo_arena"))),
        ("R15NetLobbyExpression", "channelid", "", S(NONAME)),
        ("R15NetLobbyExpression", "failedgametype", "", S(NONAME)),
        ("R15NetLobbyExpression", "id", "", T("00000000-0000-0000-0000-000000000000")),
        // Of the lobby's states exactly one is a yes.
        ("R15NetLobbyStatusExpression", "ingame", "", YES),
        ("R15NetLobbyStatusExpression", "joined", "", NO),
        ("R15NetLobbyStatusExpression", "joininglobby", "", NO),
        ("R15NetLobbyStatusExpression", "completed", "", NO),
        ("R15NetLobbyStatusExpression", "uninitialized", "", NO),
        ("R15NetLobbyStatusesExpression", "idle", "", I(0)),
        ("R15NetLobbyStatusesExpression", "menu", "", I(1)),
        ("R15NetLobbyStatusesExpression", "registering", "", I(2)),
        ("R15NetLobbyStatusesExpression", "creating", "", I(4)),
        ("R15NetLobbyStatusesExpression", "joined", "", I(9)),
        ("R15NetLobbyStatusesExpression", "ingame", "", I(11)),
        ("R15NetLobbyStatusesExpression", "terminated", "", I(13)),
        ("R15NetLobbyStatusesExpression", "creationfailed", "", I(15)),
        ("R15NetLobbyStatusesExpression", "joinerrorlobbylocked", "", I(24)),
        ("R15NetLobbyStatusesExpression", "kicked", "", I(29)),
        ("R15NetLobbyStatusesExpression", "disconnected", "", I(32)),
        ("R15NetGameReadyToTransitionExpression", "output", "", NO),
        ("R15NetPlayerMatchStatExpression", "intval", "statname:s=CombatKills userid:x5", I(3)),
        ("R15NetPlayerMatchStatExpression", "realval", "statname:s=CombatKills userid:x5", R(3.0)),
        ("R15NetPlayerMatchStatExpression", "intval", "statname:s=CombatKills userid:x9", I(0)),
        ("R15NetPlayerMatchStatExpression", "intval", "statname:s=nothing userid:x5", I(0)),
        ("R15NetPlayerHoldingUserExpression", "output", "arm:i0", S(NO_USER)),
        ("R15NetPunchExpression", "blocking", "actor:@2", NO),
        ("R15NetPunchExpression", "lefthandpunching", "actor:x123", NO),
        ("R15NetTopAwardsCountExpression", "count", "", I(0)),
        ("R15NetGoalTypeStringExpression", "goaltypestring", "goaltype:i11", T("[NO GOAL]")),
        ("R15NetLobbyOwnerIntExpression", "output", "key:t=nothing defval:i7", I(7)),
        ("R15NetLobbyOwnerIntExpression", "exists", "key:t=nothing defval:i7", NO),
        ("R15NetLobbyOwnerRealExpression", "output", "key:t=nothing defval:r0.5", R(0.5)),
        ("R15NetLobbyOwnerRealExpression", "exists", "key:t=nothing defval:r0.5", NO),
        ("R15NetLobbyMemberRealExpression", "output", "userid:x2 key:t=nothing defval:r0.5", R(0.5)),
        ("R15NetLobbyMemberRealExpression", "exists", "userid:x2 key:t=nothing defval:r0.5", NO),
        ("R15NetFlag", "value_out", "name:s=nothing", NO),
        ("R15NetReal", "value_out", "name:s=nothing", R(0.0)),
        ("R15NetSymbol", "value_out", "name:s=nothing", S(NONAME)),
        ("R15NetSymbol", "value_out", "name:s=nothing localvars:b1", S(NONAME)),
        ("R15NetPooledActorGamespaceExpression", "output", "nodeid:x123", S(NONAME)),
        ("R15NetPooledActorOwnerExpression", "owner", "actor:x123", S(NONAME)),
    ]);
}

#[test]
fn numbers_names_and_texts() {
    check(&[
        ("EqualExpression", "output", "inputa:r1 inputb:r1", R(1.0)),
        ("EqualExpression", "output", "inputa:r0 inputb:r0", R(1.0)),
        ("EqualExpression", "output", "inputa:r0.5 inputb:r0.50000006", R(1.0)),
        ("EqualExpression", "output", "inputa:r1 inputb:r1.000001", R(0.0)),
        ("EqualExpression", "output", "inputa:r1 inputb:r-1", R(0.0)),
        ("IntToStringWithOrdinalSuffix", "value_out", "value_in:i1", T("1st")),
        ("IntToStringWithOrdinalSuffix", "value_out", "value_in:i2", T("2nd")),
        ("IntToStringWithOrdinalSuffix", "value_out", "value_in:i3", T("3rd")),
        ("IntToStringWithOrdinalSuffix", "value_out", "value_in:i0", T("0th")),
        // The game looks at the last digit only.
        ("IntToStringWithOrdinalSuffix", "value_out", "value_in:i11", T("11st")),
        ("IntToStringWithOrdinalSuffix", "value_out", "value_in:i22 uppercase:b1", T("22ND")),
        ("secondstotime", "value_out", "value_in:r65.25 showminutes:b1 showseconds:b1", T("01:05")),
        ("secondstotime", "value_out", "value_in:r65.25 showminutes:b1 showseconds:b1 showtenths:b1", T("01:05.2")),
        ("secondstotime", "value_out", "value_in:r65.25 showseconds:b1", T("05")),
        ("secondstotime", "value_out", "value_in:r65.25", T("")),
        ("secondstotime", "value_out", "value_in:r0 showminutes:b1 showseconds:b1", T("00:00")),
        // No time to smooth over: there at once. No time gone by: as before.
        ("CDSpringRealExpression", "out_current", "smoothtime:r0 deltatime:r0.1 current:r1 velocity:r2 target:r5", R(5.0)),
        ("CDSpringRealExpression", "out_velocity", "smoothtime:r0 deltatime:r0.1 current:r1 velocity:r2 target:r5", R(0.0)),
        ("CDSpringRealExpression", "out_current", "smoothtime:r1 deltatime:r0 current:r1 velocity:r2 target:r5", R(1.0)),
        ("CDSpringRealExpression", "out_velocity", "smoothtime:r1 deltatime:r0 current:r1 velocity:r2 target:r5", R(2.0)),
        ("CDSpringRealExpression", "out_current", "smoothtime:r1 deltatime:r0.1 current:r5 velocity:r0 target:r5", R(5.0)),
        ("Real2BezierExpression", "output.x", "t:r0 p0.x:r1 p1.x:r9 p2.x:r9 p3.x:r4", R(1.0)),
        ("Real2BezierExpression", "output.x", "t:r1 p0.x:r1 p1.x:r9 p2.x:r9 p3.x:r4", R(4.0)),
        // (1 + 3 * 2 + 3 * 3 + 8) / 8
        ("Real2BezierExpression", "output.y", "t:r0.5 p0.y:r1 p1.y:r2 p2.y:r3 p3.y:r8", R(3.0)),
        ("SymbolConcatExpression", "value_out", "value_l:s=team value_r:t=blue", S(symbol("teamblue"))),
        ("ScriptComponentNameExpression", "output", "", S(8)),
        ("ActorNodeIDExpression", "nodeid", "actor:x123", S(0x123)),
        ("ActorNodeIDExpression", "nodeid", "", S(7)),
        ("NodeIDToActorExpression", "actordata", "actor:x123", S(0x123)),
        ("PrintFlagExpression", "output", "input:b1 message:t=m", YES),
        ("PrintIntExpression", "output", "input:i-4 message:t=m", I(-4)),
        ("PrintRealExpression", "output", "input:r1.5 message:t=m", R(1.5)),
        ("PrintSymbolExpression", "output", "input:s=a message:t=m", S(symbol("a"))),
        ("PrintActorExpression", "value_out", "scriptactor:x123 message:t=m", S(0x123)),
        ("PrintStringExpression", "output", "input:t=hello message:t=m", T("hello")),
        ("PrintStringExpression", "output", "input:t= message:t=m", T("")),
        ("BlackboardActorExpression", "actorval", "valuename:s=nothing", S(NONAME)),
        ("BlackboardSymbolExpression", "symbolval", "valuename:s=nothing", S(NONAME)),
        ("BlackboardFlagExpression", "flagval", "valuename:s=nothing", NO),
        ("BlackboardRealExpression", "realval", "valuename:s=nothing", R(0.0)),
        ("BlackboardStringExpression", "stringval", "valuename:s=nothing", T("")),
        ("ComponentExistsExpression", "output", "actor:x123 component:s=a type:s=b", NO),
        ("FirstEnabledComponentExpression", "valid", "actor:x123 type:s=a", NO),
        ("FirstEnabledComponentExpression", "componentname", "actor:x123 type:s=a", S(NONAME)),
        ("R15ArmsExpression", "left", "", I(0)),
        ("R15ArmsExpression", "right", "", I(1)),
        ("R15AIDifficultiesExpression", "dflt", "", I(3)),
        ("R15AIDifficultiesExpression", "veryeasy", "", I(0)),
        ("R15AIDifficultiesExpression", "veryhard", "", I(6)),
        ("R15NetBodyTypesExpression", "arena", "", S(symbol("arena"))),
        ("R15NetBodyTypesExpression", "combat", "", S(symbol("combat"))),
        ("R15NetPooledActorQueryExpression", "vec3output.y", "vec3def.y:r2", R(2.0)),
        ("R15NetPooledActorQueryExpression", "vec4output.w", "vec4def.w:r3", R(3.0)),
    ]);
}

/// Without a player's own machine the game's server has no friends, shop, menu or settings file.
#[test]
fn what_a_server_has_no_player_for() {
    check(&[
        ("R15NetIsFriendExpression", "output", "xplatformid:x2", NO),
        ("R15NetIsFriendExpression", "index", "xplatformid:x2", I(-1)),
        ("R15NetIsPartyMemberExpression", "output", "xplatformid:x2", NO),
        ("R15NetIsPartyMemberExpression", "index", "xplatformid:x2", I(-1)),
        ("R15NetIsProductExpression", "output", "id:s=a", NO),
        ("R15NetIsProductExpression", "index", "id:s=a", I(-1)),
        ("R15NetPartyMemberExpression", "islocal", "index:i0", NO),
        ("R15NetPartyMemberExpression", "ishost", "index:i0", NO),
        ("R15NetPartyPermissionsExpression", "pub", "", YES),
        ("R15NetPartyPermissionsExpression", "combat", "", YES),
        ("R15NetFriendExpression", "invitable", "index:i0", NO),
        ("R15NetFriendExpression", "name", "index:i0", T("")),
        ("R15NetFriendExpression", "partyid", "index:i0", S(NONAME)),
        ("R15NetItemUnlockLevelExpression", "level", "item:s=a", I(-1)),
        ("R15NetItemUnlockLevelExpression", "arenalevel", "item:s=a", I(-1)),
        ("R15NetItemUnlockLevelExpression", "combatlevel", "item:s=a", I(-1)),
        ("R15NetIsItemUnlockedExpression", "unlocked", "name:s=a", NO),
        ("R15NetIsItemActuallyUnlockedExpression", "unlocked", "name:s=a", NO),
        ("R15NetEquippedItemExpression", "item", "itemslot:s=a", S(NONAME)),
        ("R15NetBattlePassTierExpression", "numrewards", "tieridx:i0", I(-1)),
        ("R15NetBattlePassTierExpression", "xpamount", "tieridx:i0", I(-1)),
        ("R15NetBattlePassTierExpression", "isfree", "tieridx:i0", NO),
        ("R15NetBattlePassTierFromItemIdExpression", "valid", "itemid:s=a", NO),
        ("R15NetBattlePassTierFromItemIdExpression", "tier", "itemid:s=a", I(-1)),
        ("R15NetBattlePassStatsExpression", "tier", "userid:x2", I(0)),
        ("R15NetBattlePassStatsExpression", "premiumunlocked", "userid:x2", NO),
        ("R15NetStoreExpression", "valid", "", NO),
        ("R15NetStoreExpression", "id", "", S(NONAME)),
        ("R15NetStoreSlotExpression", "valid", "slotidx:i0", NO),
        ("R15NetStoreSlotExpression", "numrewards", "slotidx:i0", I(-1)),
        ("R15NetStoreSlotExpression", "price", "slotidx:i0", I(0)),
        ("R15NetStoreSlotItemExpression", "valid", "slotidx:i0", NO),
        ("R15NetStoreSlotItemExpression", "rewardid", "slotidx:i0", S(NONAME)),
        ("R15NetRewardItemExpression", "valid", "itemid:s=a", NO),
        ("R15NetRewardItemExpression", "id", "itemid:s=a", S(NONAME)),
        ("R15NetCombatPurchaseExpression", "purchased", "id:x2", NO),
        ("R15NetEarlyQuitFeatureFlagExpression", "output", "index:i0", NO),
        ("R15NetEarlyQuitPenaltyExpression", "lockoutcountdownactive", "", NO),
        ("R15NetEarlyQuitPenaltyExpression", "steadyplayerlevel", "", I(0)),
        ("R15NetXPToNextExpression", "xptonext", "level:i5", I(0)),
        ("R15NetServerProfileExpression", "received", "xplatformid:x2", NO),
        ("R15NetVoipBroadcasterExpression", "recording", "", NO),
        ("R15NetVoipIsUserMutedByPlayerExpression", "output", "xplatformid:x2", NO),
        ("R15NetIsGhostExpression", "output", "actor:@2", NO),
        ("R15NetGhostLODExpression", "ghosted", "actor:@2", NO),
        ("R15NetClientProfileFlagExpression", "exists", "key:t=a defval:b1", NO),
        ("R15NetClientProfileFlagExpression", "output", "key:t=a defval:b1", YES),
        ("R15NetClientProfileIntExpression", "exists", "key:t=a defval:i4", NO),
        ("R15NetClientProfileIntExpression", "output", "key:t=a defval:i4", I(4)),
        ("R15NetClientSettingsFlag", "output", "name:s=a defval:b1", YES),
        ("R15NetClientSettingsFlag", "valid", "name:s=a defval:b1", NO),
        ("R15NetClientSettingsInt", "output", "name:s=a defval:i4", I(4)),
        ("R15NetPartyIntExpression", "output", "key:t=a defval:i4", I(4)),
        ("R15NetPartyIntExpression", "exists", "key:t=a defval:i4", NO),
        ("R15NetPartyRealExpression", "output", "key:t=a defval:r4", R(4.0)),
        ("R15NetPartySymbolExpression", "output", "key:t=a defval:s=b", S(symbol("b"))),
        ("R15NetProfileStatIntExpression", "output", "key:t=a defval:i4", I(4)),
        ("R15NetProfileStatIntExpression", "exists", "key:t=a defval:i4", NO),
        ("R15NetProfileStatRealExpression", "output", "key:t=a defval:r4", R(4.0)),
        ("R15NetArenaProfileStatIntExpression", "exists", "key:t=a defval:i4", NO),
        ("R15NetArenaaiProfileStatIntExpression", "exists", "key:t=a defval:i4", NO),
        ("R15NetCombatProfileStatIntExpression", "exists", "key:t=a defval:i4", NO),
        ("R15NetConfigStringExpression", "output", "type:s=a key:t=b defval:t=c", T("c")),
        ("R15NetConfigStringExpression", "exists", "type:s=a key:t=b defval:t=c", NO),
        ("R15NetConfigExpression", "received", "type:s=a", NO),
        ("R15NetConfigExpression", "id", "type:s=a", T("")),
        ("R15GameSettingsExpression", "hud", "", YES),
        ("R15GameSettingsExpression", "enablestreamermode", "", NO),
        ("R15GameSettingsExpression", "announcer", "", I(10)),
        ("R15GameSettingsExpression", "voipmode", "", I(1)),
        ("R15GameSettingsExpression", "personalbubbleradius", "", R(2.0)),
        ("R15HeadsetTypeExpression", "quest", "", NO),
        ("R15HeadsetTypeExpression", "rift", "", NO),
        ("R15TouchConnectedExpression", "output", "index:i0", NO),
        ("KEYBOARDINPUTEXPRESSION", "output", "inputname:s=a", R(0.0)),
        ("MCINPUTEXPRESSION", "output", "inputname:s=a", R(0.0)),
        ("R15TriggerExpression", "active", "", NO),
        ("CanvasElementAttributesExpression", "size.x", "element:s=a", R(0.0)),
        ("CanvasUIExpression", "scale", "elementname:s=a", R(0.0)),
        ("CanvasUIExpression", "canvasname", "elementname:s=a", S(NONAME)),
        ("InstanceModelColorExpression", "output.w", "", R(0.0)),
        ("R15CustomizationElementItemExpression", "item", "", S(NONAME)),
        ("R15CustomizationSFXProgressBehaviorExpression", "isplaying", "", NO),
        ("R15EquipmentUIExpression", "num_types", "", I(-1)),
        ("R15EquipmentUIExpression", "type_sym", "", S(NONAME)),
        ("R15EquipmentUIExpression", "type", "", T("")),
        ("R15HeraldryEmissiveExpression", "secondarycolor.x", "", R(0.0)),
        ("R15InteractOutputExpression", "output", "", R(0.0)),
        ("R15ItemPreviewBehaviorExpression", "valid", "", NO),
        ("R15ItemPreviewBehaviorExpression", "item", "", S(NONAME)),
        ("R15Page2ElementEnabledExpression", "output", "", NO),
        ("R15Page2ElementIdentifierExpression", "output", "", S(NONAME)),
        ("R15StoreItemBehaviorExpression", "overriddenitem", "", S(NONAME)),
        ("R15StoreItemBehaviorExpression", "valid", "", NO),
        ("R15TextEntryExpression", "txt", "", T("")),
        ("R15UIPage2EnabledExpression", "output", "", NO),
        ("R15UIPageEnabledExpression", "output", "", NO),
        ("R15UISettingsPageCountExpression", "output", "", I(0)),
        ("R15UISettingsPageExpression", "settingcount", "pageidx:i0", I(0)),
        ("R15UISettingsPageExpression", "namesym", "pageidx:i0", S(NONAME)),
        ("ScrollableElementIndexExpression", "output", "", I(0)),
        ("ScrollablePageExpression", "currentpage", "", I(0)),
        ("SettingsUIFlagSettingExpression", "val", "pidx:i0", NO),
        ("SettingsUIFlagSettingExpression", "id", "pidx:i0", S(NONAME)),
        ("SettingsUITextEntryExpression", "output", "pidx:i0", T("")),
        ("SettingsUITextEntryExpression", "id", "pidx:i0", S(NONAME)),
        ("R15NetDamageableDequeueLocalHitInfoExpression", "index", "", I(-1)),
        ("R15NetDamageableLocalHitInfoExpression", "damage", "index:i0", R(0.0)),
        ("R15NetDamageableLocalHitInfoExpression", "valid", "index:i0", NO),
        ("R15IsPlayerGrabbingActorExpression", "output", "actor:x123 arm:i0", NO),
        ("R15ButtonInteractExpression", "pressingarm", "actor:x123", I(0)),
        ("R15ButtonInteractExpression", "maxpressdistancepercent", "actor:x123", R(0.0)),
        ("R15PlayerExpression", "velocity.x", "", R(0.0)),
        ("R15PlayerExpression", "lefthandholdingstatic", "", NO),
        ("LevelVisibleExpression", "output", "levelname:s=nothing", NO),
        ("LevelLoadingExpression", "output", "levelname:s=nothing", NO),
        ("R15TouchInteractHeldExpression", "output", "actor:x123", NO),
        // Guns, bullets and magazines.
        ("R15NetBulletDamageExpression", "output", "actor:x123", R(0.0)),
        ("R15NetGunLocalOwnerExpression", "output", "actor:x123", NO),
        ("R15NetGunOwnerUserIdExpression", "output", "actor:x123", S(NONAME)),
        ("R15NetGunTypeExpression", "output", "actor:x123", S(NONAME)),
        ("R15NetMagazineGetStateExpression", "output", "selfactor:x123", S(NONAME)),
        ("R15NetMagazineOwnerExpression", "output", "actor:x123", S(NONAME)),
        ("R15NetMagazineTypeExpression", "output", "actor:x123", S(NONAME)),
        ("R15NetPlayerEquipmentWeaponSlotExpression", "output", "actor:@2", S(NONAME)),
        ("R15NetPlayerEquipmentAbilitySlotExpression", "output", "actor:@2", S(NONAME)),
        ("R15NetPlayerEquipmentGrenadeSlotExpression", "output", "actor:@2", S(NONAME)),
        ("R15NetPlayerEquipmentWeaponArmExpression", "output", "actor:@2", I(0)),
        ("R15NetPlayerEquipmentLookupExpression", "item", "actor:@2 type:s=nothing", S(NONAME)),
        ("R15NetPlayerEquipmentLookupFromUserIDExpression", "item", "userid:x2 type:s=nothing", S(NONAME)),
        ("R15NetExplosionExpression", "neardamageradius", "actor:x123", R(0.0)),
        ("R15NetExplosionExpression", "targetcount", "actor:x123", I(0)),
        ("R15NetExplosionExpression", "nearesthitactor", "actor:x123", S(NONAME)),
        ("R15NetSensorRadiusExpression", "output", "actor:x123", R(0.0)),
        ("R15NetPropertyModifierHasTypeExpression", "output", "actor:@2 modifier:s=nothing", NO),
        ("R15NetCaptureVolumeContestedExpression", "output", "actor:x123", NO),
        ("R15NetPayloadIsAutodriveExpression", "output", "actor:x123", NO),
        ("R15NetPayloadIsPausedExpression", "output", "actor:x123", NO),
        ("R15NetPayloadLockedExpression", "output", "actor:x123", NO),
        ("R15NetPayloadNumAttackersClaimingExpression", "output", "actor:x123", I(0)),
        ("R15NetPayloadNumDefendersClaimingExpression", "output", "actor:x123", I(0)),
        ("R15TrackPointDistanceAlongTrackExpression", "output", "actor:x123", R(0.0)),
        ("R15FrisbeeExpression", "speed", "actorname:x123", R(0.0)),
    ]);
}

/// Every one of these hands on the first value of the event that began the thread.
#[test]
fn the_first_value_of_an_event() {
    let steps = [
        ("ThreadUserDataExpression", "symval"),
        ("R15NetConfigTypeExpression", "configtype"),
        ("BlackboardDelegateValueNameExpression", "output"),
        ("R15NetIAPIdExpression", "output"),
        ("R15UIPage2ElementDelegateStateExpression", "output"),
        ("UIBehaviorElementNameExpression", "output"),
    ];
    let mut s = scene();
    for (step, output) in steps {
        let text = program(
            r#"{"name": "v", "type": "symbol", "hash": "0000000000000001"}"#,
            r#"{"id": "1", "do": "SetVariable", "var": 0, "in": {"value": {"x": 0}}, "next": []}"#,
            &format!(r#"["ask", "{step}", "{output}", {{}}]"#),
            vec![step],
        );
        let text = text.replace(r#""on": "start""#, r#""on": "event", "event": "00000000000000e1""#);
        let program = Program::<Session>::load(&text, &Limits::default()).unwrap_or_else(|p| panic!("{p:?}"));
        let mut map = Map::new(vec![Row::new(Arc::new(program), 7, 8)], 1, Limits::default()).unwrap();
        map.event(Event::new(0xe1, 0xabc));
        assert_eq!(map.frame(8_000, &mut s), None);
        assert_eq!(map.variable(0, "v"), Value::Symbol(0xabc), "{step}");
    }
}

#[test]
fn a_wrong_answer_is_seen() {
    let mut s = scene();
    for row in [("R15ArmsExpression", "right", "", I(0)), ("R15NetTeamExpression", "teamname", "teamid:i0", T(""))] {
        assert!(ask(&mut s, &row).is_some(), "{row:?}");
    }
}

/// By which exit the thread goes on.
#[test]
fn steps_that_choose_a_way() {
    let mut s = scene();
    for (step, list, exit) in [
        ("R15AlignmentSwitchNode", "actor:@0", 1),
        ("R15AlignmentSwitchNode", "actor:@2", 2),
        ("R15AlignmentSwitchNode", "actor:@6", 0),
        ("R15AlignmentSwitchNode", "actor:x123", 0),
        ("R15NetLocalPlayerNode", "", 1),
        ("R15NetLocalPlayerNode", "specifyactor:b1 actor:@2", 1),
        ("R15NetGameTypeNode", "", 0),
    ] {
        let ways: Vec<String> = (0..3).map(|k| format!(r#"{{"id": "{:x}", "do": "SetVariable", "var": 0, "in": {{"value": {{"i": {k}}}}}, "next": []}}"#, k + 2)).collect();
        let steps = format!(r#"{{"id": "1", "do": "{step}", "in": {}, "next": [1, 2, 3]}}, {}"#, inputs(list), ways.join(", "));
        let map = play(&mut s, &program(r#"{"name": "v", "type": "int", "hash": "0000000000000001"}"#, &steps, "", vec![step]));
        assert_eq!(map.variable(0, "v"), Value::Int(exit), "{step} {list}");
    }
}

/// What a script writes is what the next one reads.
#[test]
fn steps_that_write_a_value() {
    let mut s = scene();
    for (step, list, asked) in [
        ("R15NetSetReal", "name:s=speed value:r2.5 localvars:b1", ("R15NetReal", "value_out", "name:s=speed localvars:b1", R(2.5))),
        ("R15NetSetSymbol", "name:s=mood value:s=good localvars:b1", ("R15NetSymbol", "value_out", "name:s=mood localvars:b1", S(symbol("good")))),
        // A shared one that no map has made stays unmade.
        ("R15NetSetReal", "name:s=speed value:r7", ("R15NetReal", "value_out", "name:s=speed", R(0.0))),
        ("R15NetSetSymbol", "name:s=mood value:s=good", ("R15NetSymbol", "value_out", "name:s=mood", S(NONAME))),
        ("R15NetResetPlayerStatsNode", "", ("R15NetPlayerMatchStatExpression", "intval", "statname:s=CombatKills userid:x5", I(0))),
    ] {
        run(&mut s, step, &inputs(list));
        check_in(&mut s, &[asked]);
    }
}

/// A variable of another script, or of the script itself, by its name.
#[test]
fn another_scripts_variable() {
    let mut s = scene();
    for (set, get, output, ty, value, is) in [
        ("SetExternalScriptReal", "ExternalScriptRealExpression", "output", "real", "value:r2.5", Value::Real(2.5)),
        ("SetExternalScriptFlag", "ExternalScriptFlagExpression", "output", "flag", "value:b1", Value::Flag(true)),
        ("SetExternalScriptSymbol", "ExternalScriptAssetElementExpression", "output", "symbol", "value:s=a", Value::Symbol(symbol("a"))),
        ("SetExternalScriptSoundSymbol", "ExternalScriptSymbolExpression", "output", "symbol", "value:s=b", Value::Symbol(symbol("b"))),
        ("SetExternalScriptActor", "ExternalScriptActorExpression", "output", "symbol", "value:x123", Value::Symbol(0x123)),
        ("SetExternalScriptInteger", "ExternalScriptIntegerExpression", "output", "int", "value:i-4", Value::Int(-4)),
    ] {
        let at = "actor:x7 component:x8 variablename:x2";
        let vars = format!(r#"{{"name": "v", "type": "{ty}", "hash": "0000000000000001"}}, {{"name": "other", "type": "{ty}", "hash": "0000000000000002"}}"#);
        let steps = format!(
            r#"{{"id": "1", "do": "{set}", "in": {}, "next": [1]}}, {{"id": "2", "do": "SetVariable", "var": 0, "in": {{"value": {{"x": 0}}}}, "next": []}}"#,
            inputs(&format!("{at} {value}"))
        );
        let map = play(&mut s, &program(&vars, &steps, &format!(r#"["ask", "{get}", "{output}", {}]"#, inputs(at)), vec![set, get]));
        assert_eq!([map.variable(0, "other"), map.variable(0, "v")], [is; 2], "{set}");
    }
}

/// The game's server sends nothing for these and changes nothing a script can ask for.
#[test]
fn steps_without_an_effect_here() {
    let mut s = scene();
    let sent = |s: &Session| s.peers.values().map(|p| p.t.queued_reliable.len()).sum::<usize>();
    let before = sent(&s);
    for step in [
        "R15NetCancelMatchNode",
        "R15NetCustomizationOverrideAlignmentNode",
        "R15NetSetLobbyMemberRealNode",
        "EnableLevelSceneSetNode",
        "ShowLevelNode",
        "SetTwoStatePositionBehaviorNode",
        "R15EnableComponentGhostNode",
        "R15EnableGrabNode",
        "R15TouchInteractSetCantMovePlayerNode",
        "R15ButtonInteractSetLockedDownNode",
        "R15ForceHoldReleaseNode",
        "R15NetChangeGrabbableNode",
        "R15SetFrisbeeSlowOnGrabNode",
        "R15NetBitFieldSetOwnerNode",
        "R15NetExplosionSetOwnerDamageModifierNode",
        "R15NetPunchEnableBlockingNode",
        "R15NetPunchEnablePunchingNode",
    ] {
        run(&mut s, step, "{}");
        assert_eq!(sent(&s), before, "{step}");
    }
    check_in(&mut s, &[("R15NetLobbyExpression", "status", "", I(11))]);
}
