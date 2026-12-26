# Maps from the CDN

**For hosts.** There is nothing to set. The server reads the same list as the players' games (EVR-Runtime): `https://raw.githubusercontent.com/echo-vrce/cdn-manifest/main/manifest.json`, with the files on `cdn.readyatdusk.com`. It loads only the server files in it, `server/prod/<map>.server.json`, about 1 to 3 MB each for the game's own levels, and never the levels themselves. It looks at the list when it starts, about every five minutes, and when a match is asked for on a map from there or on a level it doesn't know; such a match waits a few seconds at most. New and changed maps count from the next match on, without a restart; a match that runs keeps its map to its end, private restarts included. A map taken off the list gets no new matches; a list that has only the players' files takes all of them back at once. One that names nothing at all, or can't be read, changes nothing. If the CDN can't be reached, the server runs with the maps it loaded the last time, or as without custom maps. The first start waits for its maps, up to 20 seconds in all; without an answer from the list, or with maps kept from the last time, a start waits 5 seconds at most. What is late follows while the server runs. A file of which nothing comes for 20 seconds is given up and tried again at the next look; the others go on. The files are kept in `maps-cdn` in the data folder and may be deleted at any time. Your own files (`--maps`) go before the CDN's for the same level. To switch it off, write `maps_cdn=off` under `[server]` in `echocombat.ini` beside the server; another address there (`maps_cdn=https://example.com/maps`) loads `manifest.json` and the files from that folder instead. `--maps-cdn` and `ERS_MAPS_CDN` do the same and go before the file.

**For whoever keeps the list.** A server file is an entry like any other, in the list's own format:

```json
"server/prod/my_map.server.json": { "sha256": "<SHA-256 of the file>" }
```

- Upload the file to the same path first, then change the list.
- The part before `.server.json` may have letters, digits, `.`, `_` and `-`. It doesn't have to be the level's name; that is in the file.
- The file for one of the game's own levels (`mpl_arena_a.server.json`) needs nothing more: that the list names its SHA-256 is the permission.
- Change the server file together with the level it was written with. The server can't tell that they don't fit, it uses what is listed.
- A server takes 64 files, 16 MB each and 128 MB together.
- The list isn't signed. Whoever can change it decides which maps the servers host and, with a file for one of the game's own levels, how matches there run.
