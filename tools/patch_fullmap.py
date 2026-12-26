#!/usr/bin/env python3
"""POE2 macOS full-map (minimap reveal) patch.

Same-size edit of shaders/minimap_visibility_pixel.hlsl inside its host bundle,
then rewrite that one bundle with the helper's uncompressed raw_bundle format.
Also backs up / removes loose CachedHLSLShaders/Metal blobs that contain
RenderVisibility so the client can rebuild from the patched HLSL.

Does NOT touch Bundles2/_.index.bin (safe alongside Chinese localization).
Backup lives in <game>/.poe2-fullmap/ and is independent of .poe2zh-official.

Usage:
  python3 patch_fullmap.py status <game_dir>
  python3 patch_fullmap.py apply  <game_dir>
  python3 patch_fullmap.py restore <game_dir>

Exit codes: 0 ok, 2 usage/refusing, 1 failure.
Prints one JSON object to stdout.
"""
from __future__ import annotations

import json
import os
import struct
import sys
import time
from collections import OrderedDict

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import poeidx
import poeget

PATH = "shaders/minimap_visibility_pixel.hlsl"
BAK_DIR_NAME = ".poe2-fullmap"
MANIFEST = "manifest.json"

# Same-length substitutions (bytes). Force fully-revealed on; disable walkable overwrite.
SUBS = [
    (b"if(visibility_fully_revealed > 0.5f)", b"if(visibility_fully_revealed >-1.0f)"),
    (b"if(visibility_walkable_revealed > 0.5f)", b"if(visibility_walkable_revealed > 9.5f)"),
]
MARK_APPLIED = b"if(visibility_fully_revealed >-1.0f)"
MARK_STOCK = b"if(visibility_fully_revealed > 0.5f)"


def _die(msg: str, code: int = 2) -> None:
    print(json.dumps({"ok": False, "error": msg}, ensure_ascii=False))
    sys.exit(code)


def _out(obj: dict) -> None:
    print(json.dumps(obj, ensure_ascii=False))


def raw_bundle(data: bytes, gran: int = 262144) -> bytes:
    """Uncompressed Oodle-shaped bundle (same helper used by patch_tw.py)."""
    blocks = [data[i : i + gran] for i in range(0, len(data), gran)] or [b""]
    chunks = [b"\xcc\x06" + bytes(b) for b in blocks]
    sizes = [len(c) for c in chunks]
    head = struct.pack(
        "<IIQQII4I", 8, 1, len(data), sum(sizes), len(chunks), gran, 0, 0, 0, 0
    ) + struct.pack("<%dI" % len(sizes), *sizes)
    return struct.pack("<III", len(data), sum(sizes), len(head)) + head + b"".join(chunks)


def bak_root(game: str) -> str:
    return os.path.join(game, BAK_DIR_NAME)


def patch_hlsl(data: bytes) -> bytes:
    if MARK_APPLIED in data and MARK_STOCK not in data:
        return data  # already patched
    if MARK_STOCK not in data:
        raise RuntimeError("stock visibility marker not found (game update changed the shader?)")
    out = data
    for old, new in SUBS:
        if len(old) != len(new):
            raise RuntimeError("internal: substitution length mismatch")
        if old not in out:
            raise RuntimeError("expected pattern missing: " + old.decode("ascii", "replace"))
        out = out.replace(old, new, 1)
    if len(out) != len(data):
        raise RuntimeError("patched HLSL size changed")
    if MARK_APPLIED not in out:
        raise RuntimeError("patch did not apply")
    return out


def unpatch_hlsl(data: bytes) -> bytes:
    if MARK_STOCK in data and MARK_APPLIED not in data:
        return data
    out = data
    for old, new in SUBS:
        # reverse
        if new not in out:
            raise RuntimeError("patched marker missing; cannot restore from content")
        out = out.replace(new, old, 1)
    if len(out) != len(data):
        raise RuntimeError("unpatch size changed")
    return out


def open_store(game: str):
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
    return st, idx


def resolve_path(st, path: str):
    h = poeget.murmur64a(path.lower().encode())
    ent = st.files.get(h)
    if ent is None:
        raise RuntimeError("index missing " + path)
    bi, off, sz = ent
    return bi, off, sz, st.bundles[bi][0]


def find_metal_visibility(game: str):
    metal = os.path.join(game, "CachedHLSLShaders", "Metal")
    hits = []
    if not os.path.isdir(metal):
        return hits
    for name in os.listdir(metal):
        if name.startswith("._"):
            continue
        p = os.path.join(metal, name)
        if not os.path.isfile(p):
            continue
        try:
            with open(p, "rb") as f:
                data = f.read()
            if b"RenderVisibility" in data:
                hits.append(p)
        except OSError:
            continue
    return hits


def status(game: str) -> dict:
    st, _ = open_store(game)
    bi, off, sz, bname = resolve_path(st, PATH)
    raw = st.get(PATH)
    if raw is None:
        return {
            "ok": True,
            "applied": False,
            "error": "cannot read " + PATH,
            "bundle": bname,
        }
    applied = MARK_APPLIED in raw and MARK_STOCK not in raw
    stock = MARK_STOCK in raw
    metal = find_metal_visibility(game)
    bak = bak_root(game)
    has_bak = os.path.isfile(os.path.join(bak, MANIFEST))
    return {
        "ok": True,
        "applied": applied,
        "stock": stock,
        "bundle": bname,
        "offset": off,
        "size": sz,
        "metalFiles": [os.path.basename(p) for p in metal],
        "hasBackup": has_bak,
        "backupDir": bak,
    }


def _write_atomic(path: str, data: bytes) -> None:
    os.makedirs(os.path.dirname(path), exist_ok=True)
    tmp = path + ".tmp"
    with open(tmp, "wb") as f:
        f.write(data)
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, path)


def apply(game: str) -> dict:
    t0 = time.time()
    st, _idx = open_store(game)
    bi, off, sz, bname = resolve_path(st, PATH)
    hlsl = st.get(PATH)
    if hlsl is None:
        raise RuntimeError("cannot read " + PATH + " from bundle " + bname)
    if MARK_APPLIED in hlsl and MARK_STOCK not in hlsl:
        return {
            "ok": True,
            "applied": True,
            "changed": False,
            "message": "already applied",
            "bundle": bname,
            "seconds": round(time.time() - t0, 2),
        }
    patched = patch_hlsl(hlsl)
    assert len(patched) == len(hlsl) == sz

    rel_bundle = "Bundles2/" + bname + ".bundle.bin"
    if st.g.find(rel_bundle) is None:
        raise RuntimeError("bundle not on disk: " + rel_bundle)

    # Decompress host, splice same-size patch, rewrite raw bundle.
    host_raw = st.g.read_file(rel_bundle)
    host = bytearray(poeidx.decompress_bundle(host_raw))
    if off + sz > len(host):
        raise RuntimeError("slice out of range in " + bname)
    if bytes(host[off : off + sz]) != hlsl:
        raise RuntimeError("bundle slice mismatch vs extracted file (index stale?)")
    host[off : off + sz] = patched
    new_bundle = raw_bundle(bytes(host))
    # sanity
    check = poeidx.decompress_bundle(new_bundle)
    if check[off : off + sz] != patched:
        raise RuntimeError("round-trip patch verify failed")

    bak = bak_root(game)
    os.makedirs(bak, exist_ok=True)
    # Current shader is stock, so the live bundle is the original for this install.
    # Refresh the backup even if an older one remains after a game update.
    bak_bundle = os.path.join(bak, "Bundles2", bname + ".bundle.bin")
    os.makedirs(os.path.dirname(bak_bundle), exist_ok=True)
    live_src = st.g.resolve(rel_bundle) if hasattr(st.g, "resolve") else os.path.join(game, *rel_bundle.split("/"))
    with open(live_src, "rb") as rf:
        _write_atomic(bak_bundle, rf.read())

    # Backup metal visibility shaders. If the cache is currently missing, keep
    # an earlier backup instead of replacing it with nothing.
    metal_hits = find_metal_visibility(game)
    metal_bak_dir = os.path.join(bak, "CachedHLSLShaders", "Metal")
    os.makedirs(metal_bak_dir, exist_ok=True)
    metal_saved = []
    if metal_hits:
        for old in os.listdir(metal_bak_dir):
            if old.startswith("._"):
                continue
            old_path = os.path.join(metal_bak_dir, old)
            if os.path.isfile(old_path):
                os.remove(old_path)
        for mp in metal_hits:
            dest = os.path.join(metal_bak_dir, os.path.basename(mp))
            with open(mp, "rb") as rf:
                _write_atomic(dest, rf.read())
            metal_saved.append(os.path.basename(mp))
    elif os.path.isdir(metal_bak_dir):
        metal_saved = [
            name for name in os.listdir(metal_bak_dir)
            if not name.startswith("._") and os.path.isfile(os.path.join(metal_bak_dir, name))
        ]

    manifest = {
        "version": 1,
        "path": PATH,
        "bundle": bname,
        "offset": off,
        "size": sz,
        "files": [rel_bundle],
        "metalFiles": metal_saved,
        "appliedAt": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
    }
    _write_atomic(os.path.join(bak, MANIFEST), (json.dumps(manifest, ensure_ascii=False, indent=2) + "\n").encode())

    # Write patched bundle into live game
    live = os.path.join(game, *rel_bundle.split("/"))
    # LooseFS may case-fold; prefer resolved path
    if hasattr(st.g, "resolve"):
        rp = st.g.resolve(rel_bundle)
        if rp:
            live = rp
    _write_atomic(live, new_bundle)

    # Remove live Metal RenderVisibility so client rebuilds from patched HLSL
    removed = []
    for mp in metal_hits:
        try:
            os.remove(mp)
            removed.append(os.path.basename(mp))
        except OSError as e:
            removed.append(os.path.basename(mp) + "(remove failed: %s)" % e)

    return {
        "ok": True,
        "applied": True,
        "changed": True,
        "bundle": bname,
        "bundleBytes": len(new_bundle),
        "metalRemoved": removed,
        "backupDir": bak,
        "seconds": round(time.time() - t0, 2),
        "message": "full map patch applied; restart the game to load shaders",
    }


def _live_bundle_path(st, game: str, rel_bundle: str) -> str:
    live = os.path.join(game, *rel_bundle.split("/"))
    if hasattr(st.g, "resolve"):
        rp = st.g.resolve(rel_bundle)
        if rp:
            live = rp
    return live


def restore(game: str) -> dict:
    t0 = time.time()
    bak = bak_root(game)
    mpath = os.path.join(bak, MANIFEST)
    st, _ = open_store(game)
    bi, off, sz, bname = resolve_path(st, PATH)
    hlsl = st.get(PATH)
    applied = bool(hlsl) and MARK_APPLIED in hlsl and MARK_STOCK not in hlsl

    if not applied:
        # The current shader is already stock. A leftover backup may belong to
        # an older game version, so never copy it over the current bundle.
        return {
            "ok": True,
            "applied": False,
            "changed": False,
            "bundle": bname,
            "seconds": round(time.time() - t0, 2),
            "message": "current shader is already stock; left the current bundle unchanged",
        }

    rel_bundle = "Bundles2/" + bname + ".bundle.bin"
    live = _live_bundle_path(st, game, rel_bundle)
    host_raw = st.g.read_file(rel_bundle)
    host = bytearray(poeidx.decompress_bundle(host_raw))
    if hlsl is None or off + sz > len(host) or bytes(host[off : off + sz]) != hlsl:
        raise RuntimeError("bundle slice mismatch vs extracted file (index stale?)")

    restored_from = "content"
    bak_bundle = os.path.join(bak, "Bundles2", bname + ".bundle.bin")
    backup_matches = False
    if os.path.isfile(bak_bundle):
        with open(bak_bundle, "rb") as rf:
            bak_raw = rf.read()
        try:
            bak_host = poeidx.decompress_bundle(bak_raw)
        except Exception:
            bak_host = None
        if bak_host is not None and len(bak_host) == len(host):
            unpatched = unpatch_hlsl(bytes(host[off : off + sz]))
            candidate = bytearray(host)
            candidate[off : off + sz] = unpatched
            backup_matches = bytes(candidate) == bak_host

    if backup_matches:
        with open(bak_bundle, "rb") as rf:
            _write_atomic(live, rf.read())
        restored_from = "backup"
    else:
        host[off : off + sz] = unpatch_hlsl(hlsl)
        new_bundle = raw_bundle(bytes(host))
        check = poeidx.decompress_bundle(new_bundle)
        if check[off : off + sz] != bytes(host[off : off + sz]):
            raise RuntimeError("round-trip restore verify failed")
        _write_atomic(live, new_bundle)

    # Drop compiled RenderVisibility caches, including one rebuilt from the patch,
    # then put the matching original cache back only when the backup is this generation.
    removed_metal = []
    for mp in find_metal_visibility(game):
        try:
            os.remove(mp)
            removed_metal.append(os.path.basename(mp))
        except OSError as e:
            removed_metal.append(os.path.basename(mp) + "(remove failed: %s)" % e)

    restored_metal = []
    if backup_matches:
        metal_bak_dir = os.path.join(bak, "CachedHLSLShaders", "Metal")
        names = []
        if os.path.isfile(mpath):
            with open(mpath, "r", encoding="utf-8") as f:
                names = json.load(f).get("metalFiles") or []
        for name in names:
            src = os.path.join(metal_bak_dir, name)
            dst = os.path.join(game, "CachedHLSLShaders", "Metal", name)
            if os.path.isfile(src):
                os.makedirs(os.path.dirname(dst), exist_ok=True)
                with open(src, "rb") as rf:
                    _write_atomic(dst, rf.read())
                restored_metal.append(name)

    return {
        "ok": True,
        "applied": False,
        "changed": True,
        "bundle": bname,
        "restoredFrom": restored_from,
        "metalRemoved": removed_metal,
        "metalRestored": restored_metal,
        "seconds": round(time.time() - t0, 2),
        "message": "full map patch restored; restart the game",
    }


def main(argv: list[str]) -> None:
    if len(argv) < 3 or argv[1] not in ("status", "apply", "restore"):
        _die("usage: patch_fullmap.py status|apply|restore <game_dir>")
    cmd, game = argv[1], argv[2]
    if not os.path.isdir(game):
        _die("game dir not found: " + game)
    if not os.path.isfile(os.path.join(game, "Bundles2", "_.index.bin")) and not os.path.isfile(
        os.path.join(game, "Bundles2", "_.Index.bin")
    ):
        # LooseFS is case-insensitive via listdir; still require Bundles2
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
