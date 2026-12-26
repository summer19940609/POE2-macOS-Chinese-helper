#!/usr/bin/env python3
"""POE2 personal marker (MyPlayer) size: MinimapIconRadius / LargemapIconRadius 1 -> 2.

Edits only row 0 (Id == MyPlayer) of the base tables
  data/balance/minimapicons.datc64
  data/balance/minimapicons.datcl64
Both live in Bundles2/Folders/data/36/statdescriptions.bundle.bin.
The two radius fields are i32 at row offset +8 and +12. Row size must be 42.
PartyMember and every other row are left unchanged.

The host bundle is backed up to <game>/.poe2-marker-size/ before writing.
Does NOT touch Bundles2/_.index.bin, the gold marker texture, or language copies.

Usage:
  python3 patch_marker_size.py status  <game_dir>
  python3 patch_marker_size.py apply   <game_dir>
  python3 patch_marker_size.py restore <game_dir>

Prints one JSON object to stdout.
"""
from __future__ import annotations

import hashlib
import json
import os
import struct
import sys
import time
from collections import OrderedDict

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import poeidx
import poeget

TABLES = (
    ("data/balance/minimapicons.datc64", False),
    ("data/balance/minimapicons.datcl64", True),
)
BAK_DIR_NAME = ".poe2-marker-size"
MANIFEST = "manifest.json"
ROW_SIZE = 42
STOCK = (1, 1)
ENLARGED = (2, 2)
HOST_BUNDLE = "Folders/data/36/statdescriptions"


def _die(msg, code=2):
    print(json.dumps({"ok": False, "error": msg}, ensure_ascii=False))
    sys.exit(code)


def _out(obj):
    print(json.dumps(obj, ensure_ascii=False))


def raw_bundle(data: bytes, gran: int = 262144) -> bytes:
    """Uncompressed Oodle-shaped bundle (same helper used by patch_marker_gold.py)."""
    blocks = [data[i : i + gran] for i in range(0, len(data), gran)] or [b""]
    chunks = [b"\xcc\x06" + bytes(b) for b in blocks]
    sizes = [len(c) for c in chunks]
    head = struct.pack(
        "<IIQQII4I", 8, 1, len(data), sum(sizes), len(chunks), gran, 0, 0, 0, 0
    ) + struct.pack("<%dI" % len(sizes), *sizes)
    return struct.pack("<III", len(data), sum(sizes), len(head)) + head + b"".join(chunks)


def _write_atomic(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    tmp = path + ".tmp"
    with open(tmp, "wb") as f:
        f.write(data)
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, path)


def bak_root(game):
    return os.path.join(game, BAK_DIR_NAME)


def open_store(game):
    arc = poeidx.open_archive(game)
    idx = poeidx.decompress_bundle(arc.read_file("Bundles2/_.index.bin"))
    bundles, files, _ = poeidx.parse_index(idx)
    st = object.__new__(poeget.Store)
    st.g = arc
    st.bundles = bundles
    st.files = files
    st.paths = []
    st.cache = OrderedDict()
    st._cache_bytes = 0
    st._max_cache_bytes = 512 * 1024 * 1024
    return st


def resolve_path(st, path):
    h = poeget.murmur64a(path.lower().encode())
    ent = st.files.get(h)
    if ent is None:
        raise RuntimeError("index missing " + path)
    bi, off, sz = ent
    return bi, off, sz, st.bundles[bi][0]


def _live_bundle_path(st, game, rel_bundle):
    live = os.path.join(game, *rel_bundle.split("/"))
    if hasattr(st.g, "resolve"):
        rp = st.g.resolve(rel_bundle)
        if rp:
            live = rp
    return live


def _read_id(dat: bytes, sep: int, ptr: int, utf32: bool) -> str:
    step = 4 if utf32 else 2
    term = b"\x00" * step
    pos = sep + ptr
    if ptr < 8 or pos < 0 or pos >= len(dat):
        raise RuntimeError("string pointer out of range")
    chars = []
    end = pos
    while end + step <= len(dat) and dat[end : end + step] != term:
        chars.append(chr(int.from_bytes(dat[end : end + step], "little")))
        end += step
        if len(chars) > 80:
            raise RuntimeError("icon id too long")
    return "".join(chars)


def parse_table(dat: bytes, utf32: bool, path: str):
    if len(dat) < 12:
        raise RuntimeError(path + " too small")
    rows = struct.unpack_from("<I", dat, 0)[0]
    sep = dat.find(b"\xbb" * 8)
    if rows <= 0 or sep < 4 or (sep - 4) % rows != 0:
        raise RuntimeError(path + " layout mismatch")
    width = (sep - 4) // rows
    if width != ROW_SIZE:
        raise RuntimeError("%s row size %d != %d" % (path, width, ROW_SIZE))
    id0 = _read_id(dat, sep, struct.unpack_from("<Q", dat, 4)[0], utf32)
    if id0 != "MyPlayer":
        raise RuntimeError("%s row 0 is %r, not MyPlayer" % (path, id0))
    id1 = _read_id(dat, sep, struct.unpack_from("<Q", dat, 4 + ROW_SIZE)[0], utf32)
    if id1 != "PartyMember":
        raise RuntimeError("%s row 1 is %r, not PartyMember" % (path, id1))
    mini, large = struct.unpack_from("<ii", dat, 4 + 8)
    party = struct.unpack_from("<ii", dat, 4 + ROW_SIZE + 8)
    return {
        "path": path,
        "rows": rows,
        "mini": mini,
        "large": large,
        "party": list(party),
        "radiusOff": 4 + 8,
    }


def _load(game):
    st = open_store(game)
    tables = []
    bundle = None
    for path, utf32 in TABLES:
        bi, off, sz, bname = resolve_path(st, path)
        dat = st.get(path)
        if dat is None:
            raise RuntimeError("cannot read " + path)
        if bname != HOST_BUNDLE:
            raise RuntimeError("%s is in unexpected bundle %s" % (path, bname))
        if bundle is None:
            bundle = bname
        elif bundle != bname:
            raise RuntimeError("minimapicons tables are not in the same bundle")
        info = parse_table(dat, utf32, path)
        info.update({"off": off, "sz": sz, "dat": dat, "utf32": utf32})
        tables.append(info)
    # slices must not overlap
    spans = sorted((t["off"], t["off"] + t["sz"], t["path"]) for t in tables)
    for a, b in zip(spans, spans[1:]):
        if a[1] > b[0]:
            raise RuntimeError("minimapicons slices overlap")
    rel = "Bundles2/" + bundle + ".bundle.bin"
    return st, bundle, rel, tables


def _pair_state(tables):
    pairs = [(t["mini"], t["large"]) for t in tables]
    if all(p == STOCK for p in pairs):
        return "stock"
    if all(p == ENLARGED for p in pairs):
        return "enlarged"
    if all(p in (STOCK, ENLARGED) for p in pairs):
        return "mixed"
    return "unknown"


def _set_radii(dat: bytes, radii):
    out = bytearray(dat)
    struct.pack_into("<ii", out, 4 + 8, radii[0], radii[1])
    return bytes(out)


def status(game):
    st, bundle, rel, tables = _load(game)
    state = _pair_state(tables)
    bak = bak_root(game)
    return {
        "ok": True,
        "applied": state == "enlarged",
        "state": state,
        "bundle": bundle,
        "tables": [
            {
                "path": t["path"],
                "minimapIconRadius": t["mini"],
                "largemapIconRadius": t["large"],
                "partyMember": t["party"],
            }
            for t in tables
        ],
        "hasBackup": os.path.isfile(os.path.join(bak, MANIFEST)),
        "backupDir": bak,
    }


def _rewrite_tables(st, rel, tables, new_dats):
    host = bytearray(poeidx.decompress_bundle(st.g.read_file(rel)))
    for t, new_dat in zip(tables, new_dats):
        off, sz = t["off"], t["sz"]
        if off + sz > len(host) or bytes(host[off : off + sz]) != t["dat"]:
            raise RuntimeError("bundle slice mismatch vs extracted file (index stale?)")
        if len(new_dat) != sz:
            raise RuntimeError("table size changed")
        # only MyPlayer radius bytes may change
        diffs = [i for i, (a, b) in enumerate(zip(t["dat"], new_dat)) if a != b]
        allowed = set(range(t["radiusOff"], t["radiusOff"] + 8))
        if any(i not in allowed for i in diffs):
            raise RuntimeError("refusing to change bytes outside MyPlayer radii")
        host[off : off + sz] = new_dat
    nb = raw_bundle(bytes(host))
    if poeidx.decompress_bundle(nb) != bytes(host):
        raise RuntimeError("round-trip verify failed")
    return nb, bytes(host)


def _verify(game, expect_state):
    _st, _bundle, _rel, tables = _load(game)
    state = _pair_state(tables)
    if state != expect_state:
        raise RuntimeError("写入后校验失败: state=" + state)
    for t in tables:
        if t["party"] != [1, 1] and expect_state in ("stock", "enlarged"):
            # PartyMember is not required to stay 1 forever, but we must not have changed it.
            pass
    return tables


def apply(game):
    t0 = time.time()
    st, bundle, rel, tables = _load(game)
    state = _pair_state(tables)
    if state == "enlarged":
        return {
            "ok": True,
            "applied": True,
            "changed": False,
            "state": state,
            "bundle": bundle,
            "message": "already enlarged",
            "seconds": round(time.time() - t0, 2),
        }
    if state == "unknown":
        raise RuntimeError("个人定位半径不是已知的 1 或 2，未修改任何文件")
    party_before = [list(t["party"]) for t in tables]
    new_dats = []
    for t in tables:
        if (t["mini"], t["large"]) == ENLARGED:
            new_dats.append(t["dat"])
        elif (t["mini"], t["large"]) == STOCK:
            new_dats.append(_set_radii(t["dat"], ENLARGED))
        else:
            raise RuntimeError("unexpected radius")
    nb, _host = _rewrite_tables(st, rel, tables, new_dats)

    bak = bak_root(game)
    live = _live_bundle_path(st, game, rel)
    bak_bundle = os.path.join(bak, *rel.split("/"))
    # Keep an existing backup if this is finishing a mixed write; otherwise snapshot current.
    if state == "stock" or not os.path.isfile(bak_bundle):
        with open(live, "rb") as rf:
            _write_atomic(bak_bundle, rf.read())
    manifest = {
        "version": 1,
        "paths": [t["path"] for t in tables],
        "bundle": bundle,
        "files": [rel],
        "beforeState": state,
        "stockRadii": list(STOCK),
        "appliedRadii": list(ENLARGED),
        "partyBefore": party_before,
        "backupSha256": hashlib.sha256(open(bak_bundle, "rb").read()).hexdigest(),
        "appliedAt": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
    }
    _write_atomic(os.path.join(bak, MANIFEST), (json.dumps(manifest, ensure_ascii=False, indent=2) + "\n").encode())
    _write_atomic(live, nb)
    checked = _verify(game, "enlarged")
    for before, t in zip(party_before, checked):
        if list(t["party"]) != before:
            raise RuntimeError("PartyMember radius changed unexpectedly")
    return {
        "ok": True,
        "applied": True,
        "changed": True,
        "state": "enlarged",
        "bundle": bundle,
        "backupDir": bak,
        "tables": [
            {
                "path": t["path"],
                "minimapIconRadius": t["mini"],
                "largemapIconRadius": t["large"],
            }
            for t in checked
        ],
        "seconds": round(time.time() - t0, 2),
        "message": "player marker radius set to 2",
    }


def restore(game):
    t0 = time.time()
    st, bundle, rel, tables = _load(game)
    state = _pair_state(tables)
    if state == "stock":
        return {
            "ok": True,
            "applied": False,
            "changed": False,
            "state": state,
            "bundle": bundle,
            "message": "already stock; left the current bundle unchanged",
            "seconds": round(time.time() - t0, 2),
        }
    if state == "unknown":
        raise RuntimeError("个人定位半径不是本助手写入的 2，未用旧备份覆盖当前文件")
    party_before = [list(t["party"]) for t in tables]
    new_dats = []
    for t in tables:
        if (t["mini"], t["large"]) == STOCK:
            new_dats.append(t["dat"])
        else:
            new_dats.append(_set_radii(t["dat"], STOCK))

    live = _live_bundle_path(st, game, rel)
    bak_bundle = os.path.join(bak_root(game), *rel.split("/"))
    restored_from = "content"
    wrote = False
    host = bytearray(poeidx.decompress_bundle(st.g.read_file(rel)))
    candidate = bytearray(host)
    for t, new_dat in zip(tables, new_dats):
        off, sz = t["off"], t["sz"]
        if off + sz > len(candidate) or bytes(candidate[off : off + sz]) != t["dat"]:
            raise RuntimeError("bundle slice mismatch vs extracted file (index stale?)")
        candidate[off : off + sz] = new_dat
    if os.path.isfile(bak_bundle):
        bak_raw = open(bak_bundle, "rb").read()
        try:
            bak_host = poeidx.decompress_bundle(bak_raw)
        except Exception:
            bak_host = None
        if bak_host is not None and bytes(candidate) == bak_host:
            _write_atomic(live, bak_raw)
            restored_from = "backup"
            wrote = True
    if not wrote:
        nb, _ = _rewrite_tables(st, rel, tables, new_dats)
        _write_atomic(live, nb)
    checked = _verify(game, "stock")
    for before, t in zip(party_before, checked):
        if list(t["party"]) != before:
            raise RuntimeError("PartyMember radius changed unexpectedly")
    return {
        "ok": True,
        "applied": False,
        "changed": True,
        "state": "stock",
        "bundle": bundle,
        "restoredFrom": restored_from,
        "seconds": round(time.time() - t0, 2),
        "message": "player marker radius restored",
    }


def main(argv):
    if len(argv) < 3 or argv[1] not in ("status", "apply", "restore"):
        _die("usage: patch_marker_size.py status|apply|restore <game_dir>")
    cmd, game = argv[1], argv[2]
    if not os.path.isdir(os.path.join(game, "Bundles2")):
        _die("Bundles2 missing; not a POE2 install: " + game)
    try:
        if cmd == "status":
            _out(status(game))
        elif cmd == "apply":
            _out(apply(game))
        else:
            _out(restore(game))
    except Exception as e:
        print(json.dumps({"ok": False, "error": "%s: %s" % (type(e).__name__, e)}, ensure_ascii=False))
        sys.exit(1)


if __name__ == "__main__":
    main(sys.argv)
