# A program, version 1

A program is the server half of one script, as UTF-8 JSON. `examples/king_of_the_hill.json` is a readable one. A key given twice, a jump or value that doesn't exist, an unknown operator or a step the server lacks: the program is refused as a whole.

Names of events, variables and functions are the game's 64-bit name hashes, written as 16 hex digits (`echo_script::symbol` makes them, `wire::symbol::symbol` in the server does too). They are never JSON numbers, since many readers lose the last digits of those.

| Field | Holds |
|---|---|
| `program` | `1` |
| `name` | For messages |
| `threads` | How many threads the script has, 8 if missing |
| `vars` | `name`, `hash`, `type` (`int`, `real`, `flag`, `symbol`, `actor`, `string`, `real2`, `real3`, `real4`, `rotation`) and `start`: the bits in hex, or the text for a `string`. The last four types have `starts`: words of 16 hex digits with two 32-bit floats each, the first in the low half |
| `starts` | `on` (`init`, `start` or `event`) and `step`. For an event also `event`, and if wanted `actor` and `component` (only when this one sent it), `limit` (so many of its threads at once), `once` (`limit` counts ended threads too), `shouldexecute` (a condition) |
| `functions` | `name`, `hash`, `alias` (a second hash), `step` (-1: does nothing), `params`: the types of its inputs and outputs, at most 12 |
| `steps`, `values` | See below |
| `needs` | The server's steps it uses, for people. Not read |

**A step** is `{"id", "do", "in", "next"}`. `id` is unique and stands in messages. `do` is the game's name for the step. `next` lists the step each exit leads to; -1, or no entry, ends the thread.

**An input** is one of `{"i": 5}`, `{"r": 1.5}`, `{"b": true}`, `{"s": "<hash>"}`, `{"a": "<actor>"}`, `{"t": "text"}` (at most 63 bytes), `{"v": [x, y, z]}` (2 to 4 numbers) or `{"x": n}`, which is value number n.

**A value** is a list, and uses only values before it:

| Form | Gives |
|---|---|
| `["var", n]` | Variable n |
| `["param", k]` | Input or output k of the function the thread runs in |
| `["out", "<step id>", k]` | Output k of that `CallFunction`, as of its last end |
| `["lane", n, k]` | Number k (0 to 3) of the vector value n |
| `["op", name, inputs]` | An operator, see below |
| `["ask", name, output, inputs]` | The answer of one of the server's steps |

## How it runs

A script has a fixed number of threads. A thread runs from step to step within one frame until a step waits. A round of a loop or a call of a function is a *body*; it ends when all threads in it have ended, forked ones too. Without a free thread, a start or a fork is dropped, and a loop, a call or a clip tries again next frame.

These steps are the interpreter's own. Everything else is a step of the server.

| Step | |
|---|---|
| `Branch` (`condition`) | Exit 0 if true, else exit 1 |
| `SetVariable` (`var`, `value`) | Turned into the variable's type |
| `DelayNode` (`time`), `RandomDelayNode` (`time.l`, `time.h`), `WaitAFrameNode` | Seconds; a length drawn on arriving; one frame |
| `WaitUntil` (`condition`), `WaitForEvent` (`event`, `actor`) | Looks again each frame; waits for the next such event |
| `While` (`condition`), `ForLoop` (`count`), `Repeat` (`value`) | Exit 0 is the body, exit 1 what follows. `While` and `Repeat` do at most one round a frame |
| `Fork` | Exit 0 on this thread, exit 1 on a new one |
| `Join` (`count`) | The arrival that makes it `count` goes on by exit 0, the others by exit 1 |
| `Toggle`, `Random`, `Shuffle` | Exits 0 and 1 in turn; one by chance; each once in random order, at most 30 |
| `Switch` (`value`, `cases`: `[symbol, exit]`) | The case, else the one for `ffffffffffffffff`, else exit 0 |
| `CallFunction` (`fn`, `p0`...), `SetFunctionOutput...` (`param`, `value`) | Goes on when the function has ended |
| `CallExternalFunction` (`actor`, `function`, `wait`, `p0`...) | A function of a script on another object, called at the end of the frame |
| `SetExternalScript...`, and `ExternalScript...Expression` as a question | Writes and reads a variable of a script on another object |
| `SendEvent`, `SendEventNode`, `SendEventGlobalNode` | To this script at once; to one object or all scripts in the next frame |
| `PlayTimeline` (`clips`: `[start ms, end ms, step]`) | Begins each clip at its time, goes on when the last end is reached |
| `End` | Ends the thread |

In one frame: threads for `init` and `start` (first frame only), the events since the last frame with those from players first, then every script in the order of the rows and every thread by its number, then calls and events between scripts.

"Nobody" is all bits set, as in the game. A filter on a variable that holds "nobody" lets only events about nobody through.

Questions with the output `isserver` or `isdedicatedserver` are answered with true.

## Operators

`src/ops.rs` has the full list with their inputs. Integers have 32 bits and wrap, reals are 32-bit floats, texts hold 63 bytes. Where the usual meaning isn't enough:

- `MinNumber` is `a < b ? a : b`, `MaxNumber` is `a > b ? a : b`: with "not a number" in `a` the result is `b`.
- `NumberToInteger` cuts. What doesn't fit gives -2147483648.
- `SafeDivideNumbers` by 0 gives `a`. `DivideIntegers` and `RemainderIntegers` by 0 give 0; in the game the processor stops there.
- `And`, `Or` and `Select...` look at the later inputs only if they matter.
- Sine, square root, arc cosine, power and rounding copy the game's own, tables included, so every host gets the same bits.
- An actor is its 64-bit id. `ActorGamespace`, `ActorIndex`, `ActorIndexHigh` and `ActorGeneration` only tell whether it is set.
- `RandomInteger` and the random steps draw from xorshift64*, one per script, seeded by the server. The game's own dice fall differently.

## Limits

One unit of work is a step looked at, a value worked out, a thread started or an event handed out. Texts, sine and the like cost more (`Op::price`), a step of the server costs its `price`.

| | Most | Then |
|---|---|---|
| Size of a program | 1 MiB, 16,384 steps, 32,768 values, 4,096 variables, 1,024 each of starts, functions and threads | Refused |
| Commas and opening brackets, nesting of the JSON | 250,000, 16 levels | Refused |
| Memory while running, one script and a map | 4 MiB, 32 MiB, counted before it is taken | Refused |
| Scripts in a map | 1,024 | Refused |
| Loops and calls inside each other | 64 | Waits |
| Work of a script in a frame | 20,000 units | The rest of its frame is dropped: a fault |
| Work of a map in a frame | 60,000 units | The other scripts wait a frame; a fault for the busiest one |
| Work for handing out players' events | 5,000 units a script | The rest is dropped, no fault |
| Waiting events, a script | 256 from players, 256 from the server | More are dropped and counted |
| Events between scripts, a frame | 4,096 | More are dropped |
| The server's own time (`Host::out_of_time`) | The server decides | Goes on next frame, no fault. 600 such frames more than good ones end the match |

Ten faults within 60 seconds stop a script. Unless its row is `optional`, `Map::frame` then returns an `End` for this match.
