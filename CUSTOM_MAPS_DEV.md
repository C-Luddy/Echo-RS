# Custom maps for Echo-RS: in development

> **Still in development and testing. Don't use this branch for a public server yet.**
> Tested in the real game: a show map and the arena, before `beta`'s v0.9.1 to v0.9.3 were merged. Everything else, and this state, was played by test clients only. It has not run on a beta server.
> It has everything of `beta` up to `14c11d5` (v0.9.3). It began on `1d287c1` (v0.8.7).

Echo-RS knows the objects, goals and walls of the game's own levels. This branch lets it host any map: it reads them from one small file for each map, `<level>.server.json`, which the map's editor (EchoConstruct) writes. The map's own game mode can be in that file too, as a script that the server runs.

Nothing here is made for one map or one mode. The arena, combat and lobby files go through the same code as a custom map.

## What is new

### Maps from files
- Reads and checks `<level>.server.json`: network ids, variables, events, places, collision, loose objects, moving objects, match rules, modes and scripts.
- Goals, spawn points, zones, doors, breakable walls, pickups and loose objects come from the file, not from tables in the server.
- Rules such as match time, rounds, points and respawn times come from the map and can differ from map to map.
- More than one disc in a match. More than two goals.
- Capture points and payloads on a map's own places and paths.
- Works for arena, combat and social lobby levels. A file can also run one of the game's own levels by that level's own scripts.
- A damaged or hostile file is refused with a reason in the log, and the server goes on.

### Map scripts
- A script runner with fixed limits: a set amount of work for each frame and 4 ms by the clock. A script that keeps going over is stopped.
- Scripts have no access to files, the network, bans or accounts.
- Scripts can use timers, variables shared with the players, events, zones, scores, damage, teams, objects, doors and the match's state.
- They are read from JSON once, when the map loads, and compiled into a compact form for speed.
- A script that needs something the server lacks is named in the log.
- Examples: king of the hill, infection, gun game, zone points, race, tag.

### Maps by themselves, from the community's list
- The server reads the same list as the players' games (`echo-vrce/cdn-manifest`) and downloads only the small server files (`server/prod/*.server.json`), never the levels.
- It looks at the start, about every five minutes, and when a match on an unknown map is asked for. No restart is needed; a running match keeps its map.
- Every file must have the SHA-256 that the list names. **The list itself isn't signed.**
- **On by default.** Off: `maps_cdn=off` under `[server]` in `echocombat.ini`, or `--maps-cdn off`.

### New options

| Option | What it does |
|---|---|
| `--maps` | A folder with map files of your own |
| `--maps-cdn` | Another address for the list, or `off` |
| `--match-map` | Every arena and combat match opens on this map (built-in backend) |
| `--lobby-map` | Every social lobby opens on this map (built-in backend) |
| `--stock-map` | Allows a file of your own to change one of the game's levels |
| `--loading-limit` | Removes a player who is still loading after so many seconds |
| `--custom-map-rewards` | Wins, statistics and XP count on custom maps too |
| `--script-times` | Logs how long each match's scripts took |

### Changes that don't need a map file
- Matches on levels that aren't the game's own give no wins, statistics or XP, unless `--custom-map-rewards` is set.
- An own goal tells the speed and distance of its throw, and gives the points of the place it came from.

How often and how the server sends its messages is `beta`'s (v0.9.3), for custom maps too: a variable goes out when it changes and again until the player has confirmed it.
So is the size of teams: four at most in a public arena (v0.9.0). A map's `team_size` can only make it smaller.

## What we measured
Measured on v0.8.7, before `beta` sent only changes, and not measured again since. With test clients on one PC (Ryzen, 4.3 GHz), 60 full servers at once:

| | Before | This branch |
|---|---|---|
| One processor, arena with 8 players | 6.1 % | 7.0 % by its file, 6.2 % without |
| One processor, Dyson with 8 players | 8.2 % | 8.0 % by its file, 8.2 % without |
| Memory, arena with 8 players | 6 MB | 70 MB by its file |
| Memory, combat with 8 players | 17 MB | 73 MB by its file |

A map's scripts take about 45 µs a frame on average in arena and Dyson; the longest frame took 0.8 ms.
On v0.9.3 a full arena with 8 players costs 46.9 ms of processor time for each second of play by the built-in rules and 51.8 ms by a file, against 47.4 ms before (side by side, on a PC in use). By a file the first match needs 72 MB of memory instead of 7, each further one on the same map about 3 MB.

## Not tested yet
- Combat and lobby by a file in Echo VR itself, a beta server, Quest, servers that run for days.
- The real list. Downloads were tried against a made-up one on the same PC.
- A server with real players' accounts. **Copy your `accounts` folder before you try this branch.**

## Known limits
- Of the 1,664 kinds of steps in the game's own scripts, none is missing. 15 are built without a test, 184 answer no, 0 or empty with the reason written down, and 541 can't be exported by the editor.
- Two of the engine's events never reach scripts: `Actorhit` and `ongamespacedisabled`. A gun's `Fired`, `OwnerConnected` and `OwnerDisconnected`, and turrets that nobody holds, need their values in the map file; they were tried in tests only.
- A script that another one switches off goes on. In the game only its events do; its waits and loops stand still.
- Two teams at most. No computer players. No new weapons or ways to move, because those are in the game itself.
- Private combat on the game's own levels keeps the built-in rules while EchoCombat is on.
- Changed variables are hardly limited: a map that changes 900 of them in every frame cost each player about 720 KB a second on v0.8.7.
- A player with a changed game can remove objects that a map's scripts made. The server slows that to 20 a second.
- The server doesn't notice when a player has another version of the map.

## Where to look
- `crates/echo-server-map`: reads and checks the files. `FORMAT.md` is the format, `CDN.md` is for whoever keeps the list.
- `crates/echo-script`: runs the scripts.
- `src/engine/map_file.rs`, `map_cdn.rs`, `scripts.rs` and `steps_*.rs`: join both to a match.

## Try it
1. Build as usual and start the server with a folder of its own: `--maps my_maps --maps-cdn off`.
2. Put a map's `.server.json` into that folder before the start. The log says `map file loaded`, or why not.
3. Add `--match-map <level name>`. Players need the level itself (`.kfclvl`) in their game.

No scripts, levels or other assets of the game are included.
