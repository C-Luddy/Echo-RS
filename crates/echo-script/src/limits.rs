/// How much scripts may use (FORMAT.md, "Limits"). One unit of work is a step looked at, a value worked out, a thread
/// started or an event handed out.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Size of one program's text.
    pub program_bytes: usize,
    pub steps: usize,
    pub values: usize,
    pub threads: usize,
    /// Values that use each other, one behind the other.
    pub value_depth: u16,
    /// Loops and calls inside each other.
    pub nesting: u8,
    /// Scripts running in one map.
    pub scripts: usize,
    /// Memory of one running script, and of all of a map's.
    pub script_bytes: usize,
    pub map_bytes: usize,
    /// Work one script may do in one frame, and all of a map's together.
    pub script_work: u32,
    pub map_work: u32,
    /// Work for handing out players' events, on top of the script's own. So players can't use up a script's work.
    pub player_work: u32,
    /// Events that can wait for one script, from players and from the server each.
    pub events_waiting: usize,
    /// So many frames over the limit within `fault_memory_us` stop a script. At most 16.
    pub faults: usize,
    pub fault_memory_us: i64,
    /// So many frames more out of the host's time than within it end the match.
    pub late_frames: u32,
    /// When scripts alone decide the end of a match, it ends after this without a winner.
    pub longest_match_us: i64,
    /// Load programs that ask for steps this server lacks. Such a step does nothing, such a question gets 0, and
    /// [`Program::missing_steps`](crate::Program::missing_steps) names them. For trying things out.
    pub allow_missing_steps: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            program_bytes: 1 << 20,
            steps: 16_384,
            values: 32_768,
            threads: 1024,
            value_depth: 64,
            nesting: 64,
            scripts: 1024,
            script_bytes: 4 << 20,
            map_bytes: 32 << 20,
            script_work: 20_000,
            map_work: 60_000,
            player_work: 5_000,
            events_waiting: 256,
            faults: 10,
            fault_memory_us: 60_000_000,
            late_frames: 600,
            longest_match_us: 3_600_000_000,
            allow_missing_steps: false,
        }
    }
}
