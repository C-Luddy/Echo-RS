# Hosting with Apollo

This branch is Echo-RS with one addition: arena matches are sent to Apollo, which looks for cheaters. Nothing else about the server is
different, and without a `central.json` it sends nothing at all.

## Set it up

1. Get your own `central.json` from whoever invited you to host.
2. Unzip the server into a **new, empty folder** and put `central.json` next to `echo-rust-server.exe`.
3. Open `echo-server-launcher.exe`, sign in with Discord, and pick your guilds and region.
4. Leave *Record arena matches* on, then start the server.

It works when the log says `matches are sent to Apollo` and `Apollo answers`.

## Update

Stop the server when nobody is on it, unzip the new version over the old files, and start it again. The launcher's own updates are off,
because they would put the normal server back.

## If something is wrong

| Problem | Fix |
|---|---|
| The log says nothing about Apollo | `central.json` must be next to `echo-rust-server.exe`, and not be called `central.json.txt` |
| `central.json can't be used` | Ask for a new file |
| `Apollo can't be reached` | Check your internet. Matches wait on your PC and are sent later |

## What it sends

Only arena matches: what the players' games send to the server, their names, account numbers and connection quality, and the match's
replay if Apollo asks for it. **Never** IP addresses, your sign-in, your files, voice, or lobby and combat matches. Please tell your
players that matches are recorded and checked.

Never share your `central.json`. If it gets out, say so and you get a new one.

The code for it: `src/engine/apollo.rs`, `feed.rs` and `wire_apollo.rs`.
