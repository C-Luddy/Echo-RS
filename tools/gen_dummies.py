"""The training dummies' body parts, for blasts and STUN FIELDs on them.

    python tools/gen_dummies.py <echo _data/5932408047/rad15/win10> [--check]

A dummy is a damageable actor of its level (`DAMAGEABLES`: 56-byte rows, the
row is the slot hits name) with 16 convex bodies (`CPhysicsResource`, flags
0x80080008), in this order: left arm 0-2, left leg 3-5, torso 6-7, head 8,
right leg 9-11, right arm 12-14, chest 15. Native's volume query (echovr.exe
0x001992d0) tests each part's world bounding box and reports the box's middle:
every point native reported on one (38, 2026-11-16 to 2026-12-08) is one of
these to 0.01 mm.

Eight of the lobby's walk: `PATHS` has an instance of the mover script
6f6afc66bee5d2a6 for each, naming the actor it moves.

Writes src/engine/data/dummies.txt: `lobby|war_room slot part` and the box's
lowest and highest corner (m), and after a walking dummy's parts
`lobby slot path`: seconds a leg, 1 round or 2 back and forth, where the
actor rests, and its points.
"""
import struct
import sys
from pathlib import Path

import gen_combat_collision as collision  # noqa: E402 (sets the path for echopkg)
import echopkg  # noqa: E402
import gen_combat_maps as maps  # noqa: E402

LEVELS = {"lobby": "mpl_lobby_b_combat", "war_room": "mpl_combat_war_room"}
PART_FLAGS = 0x80080008
OUT = collision.DATA / "dummies.txt"
PATHS = 0xD99F6BBD8009C92C
# The script's `speed` (seconds a leg), its points' keys, the actor it moves.
SPEED, MOVED = bytes.fromhex("b4418ac9c9c72de3"), bytes.fromhex("dcd5e44d4cacd654")
NONE = 2**64 - 1


def parts(m: echopkg.Manifest, level: int) -> dict:
    """Actor -> its parts' boxes."""
    d, t = m.get(collision.ACTOR_BODIES, level), m.get(maps.NAMES, level)
    index, table = maps.name_index(t), maps.transforms(t)
    n = struct.unpack_from("<Q", d, 0x28)[0]
    out = {}
    for i in range(n):
        _, actor, shape = struct.unpack_from("<QQ16xQ", d, len(d) - 40 * (n - i))
        body = m.get(collision.CPHYS, shape)
        if actor not in index or not body:
            continue
        row = table + 48 * index[actor]
        q, at, by = struct.unpack_from("<4f", t, row), struct.unpack_from("<3f", t, row + 16), struct.unpack_from("<3f", t, row + 28)
        for flags, bq, pos, scale, verts, _ in collision.bodies(body):
            if flags == PART_FLAGS and verts:
                w = [collision.place(collision.place(v, bq, pos, scale), q, at, by) for v in verts]
                out.setdefault(actor, []).append([f(v[k] for v in w) for f in (min, max) for k in range(3)])
    return {a: p for a, p in out.items() if len(p) == 16}


def paths(m: echopkg.Manifest, level: int) -> dict:
    """Actor -> (seconds a leg, 1 round or 2 back and forth, its rest place, its points)."""
    d, t = m.get(PATHS, level), m.get(maps.NAMES, level)
    index, table = maps.name_index(t), maps.transforms(t)
    place = lambda a: struct.unpack_from("<3f", t, table + 48 * index[a] + 16)
    out, at = {}, -1
    while (at := d.find(MOVED, at + 1)) >= 0:
        actor = struct.unpack_from("<Q", d, at + 8)[0]
        speed = d.rfind(SPEED, max(0, at - 0x360), at)
        if actor not in index or speed < 0:
            continue
        # 24-byte rows (speed, mode, enabled), then the points' 32-byte rows.
        points = [struct.unpack_from("<Q", d, row + 8)[0] for row in range(speed + 72, at - 15, 32)]
        out[actor] = (struct.unpack_from("<f", d, speed + 8)[0], d[speed + 32], place(actor), [place(p) for p in points if p != NONE and p in index])
    return out


def main() -> None:
    m = echopkg.Manifest(Path(sys.argv[1]), "48037dc70b0ecab2")
    lines = ["# tools/gen_dummies.py: level slot part, the part's box (low x y z, high x y z)"]
    for name, level in LEVELS.items():
        symbol = echopkg.sym(level)
        found, walks = parts(m, symbol), paths(m, symbol) if name == "lobby" else {}
        d = m.get(maps.DAMAGEABLES, symbol)
        count = struct.unpack_from("<Q", d, 0x28)[0]
        slots = {struct.unpack_from("<Q", d, 64 + 56 * i)[0]: i for i in range(count)}
        print(name, count, "damageables,", len(found), "dummies in slots", sorted(slots.get(a, -1) for a in found))
        for actor in sorted(found, key=lambda a: slots[a]):
            for k, box in enumerate(found[actor]):
                lines.append(f"{name} {slots[actor]} {k} " + " ".join(f"{c:.9g}" for c in box))
            if actor in walks:
                leg, mode, rest, points = walks[actor]
                lines.append(f"{name} {slots[actor]} path " + " ".join(f"{c:.9g}" for c in (leg, mode, *rest, *(c for p in points for c in p))))
    text = "\n".join(lines) + "\n"
    if "--check" not in sys.argv:
        OUT.write_text(text, newline="\n")
    elif OUT.read_text() != text:
        sys.exit("dummies.txt is not what these packages give")


if __name__ == "__main__":
    main()
