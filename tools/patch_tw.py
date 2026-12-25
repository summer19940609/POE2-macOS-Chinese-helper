# Traditional / Simplified Chinese patch for PoE2 Mac Content.ggpk (GGPK v4) and Steam Bundles2/.
# SAFETY: only writes to a path ending in ".patchtest". Refuses anything else.
import sys, os, struct, re, hashlib, time, json
from concurrent.futures import ThreadPoolExecutor
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import poeidx, poeget

_args = sys.argv[1:]
SC_MODE = False
FONT_BOLD = False
MARK_MAIN_QUESTS = True
USE_GLOSSARY = False
QUEST_FONT = "large"  # std (32/29) | large (38/36) | xl (42/38)

def _take_flag(name):
    if name in _args:
        _args.remove(name)
        return True
    return False

def _take_opt(name, default):
    if name in _args:
        i = _args.index(name)
        if i + 1 < len(_args):
            v = _args[i + 1]
            del _args[i:i + 2]
            return v
        del _args[i]
    return default

SC_MODE = _take_flag("--sc")
FONT_BOLD = _take_flag("--font-bold")
if _take_flag("--no-mark-main-quests"):
    MARK_MAIN_QUESTS = False
if _take_flag("--mark-main-quests"):
    MARK_MAIN_QUESTS = True
USE_GLOSSARY = _take_flag("--poe2-glossary")
QUEST_FONT = _take_opt("--quest-font", "large")
QUEST_FONT_SIZES = {"std": None, "large": (38, 36), "xl": (42, 38)}
if QUEST_FONT not in QUEST_FONT_SIZES:
    sys.exit("refusing: unknown --quest-font: " + QUEST_FONT)

STEAM_MODE = False
SOURCE_OVERLAY = None
if len(_args) >= 3 and _args[0] == "--steam":
    STEAM_MODE = True
    GAME_DIR = _args[1]
    TARGET = _args[2]
    SOURCE_OVERLAY = _args[3] if len(_args) >= 4 and _args[3] else None
    if not os.path.isdir(GAME_DIR):
        sys.exit("refusing: steam game directory not found: " + GAME_DIR)
else:
    TARGET = _args[0]

if SC_MODE:
    import opencc_t2s
    if USE_GLOSSARY:
        opencc_t2s.set_glossary(True)

if not TARGET.endswith(".patchtest"):
    sys.exit("refusing: target must end with .patchtest")
HOST_BUNDLE = "Folders/data/36/statdescriptions"
TW = "data/balance/traditional chinese/"
t0 = time.time()
def log(*a): print("[%5.1fs]" % (time.time() - t0), *a, flush=True)

# ---------------- read phase (rb) ----------------
_arc = poeidx.open_archive(GAME_DIR, overlay=SOURCE_OVERLAY) if STEAM_MODE else poeidx.open_archive(TARGET)
idx_raw = _arc.read_file("Bundles2/_.index.bin")
idx = bytearray(poeidx.decompress_bundle(idx_raw))
if STEAM_MODE:
    _bundles, _files, paths, _reps_start = poeidx.scan_index_paths(
        idx, (b"traditional chinese", b"statdescriptions/")
    )
    st = object.__new__(poeget.Store)
    st.g = _arc
    st.bundles = _bundles
    st.files = _files
    st.paths = paths
    from collections import OrderedDict
    st.cache = OrderedDict()
    st._cache_bytes = 0
    st._max_cache_bytes = 512 * 1024 * 1024
else:
    st = poeget.Store(TARGET)
    paths = st.paths
log("index", len(idx), "bytes")

def _extract_many(req_paths):
    """Steam mode: read compressed bundles sequentially (no USB exFAT seek thrash),
    then decompress & extract ONLY requested slices in parallel (avoids holding 3.4 GB raw)."""
    out = {}
    if not STEAM_MODE:
        for p_ in sorted(set(req_paths), key=st.bundle_index):
            out[p_] = st.get(p_)
        return out
    by_bundle = {}
    for p_ in set(req_paths):
        h_ = poeget.murmur64a(p_.lower().encode())
        ent = st.files.get(h_)
        if ent is None:
            out[p_] = None
            continue
        bi, off, sz = ent
        bname = st.bundles[bi][0]
        by_bundle.setdefault(bname, []).append((p_, off, sz))
    jobs = []
    for bname in sorted(by_bundle):
        rel = "Bundles2/" + bname + ".bundle.bin"
        if st.g.find(rel) is None:
            for p_, _, _ in by_bundle[bname]:
                out[p_] = None
            continue
        raw = st.g.read_file(rel)
        jobs.append((raw, by_bundle[bname]))
    def _unpack_job(job):
        raw, items = job
        buf = poeidx.decompress_bundle(raw)
        return [(p_, buf[off:off + sz]) for p_, off, sz in items]
    with ThreadPoolExecutor(max_workers=4) as ex:
        for res in ex.map(_unpack_job, jobs):
            for p_, data in res:
                out[p_] = data
    return out

patched = {}  # english path -> new bytes

# 1. tables (extract EN+TW slices in one sequential-read + parallel-decompress pass)
tw_tables = [(p, "data/balance/" + p[len(TW):]) for p in paths if p.lower().startswith(TW)]
_tbl_bytes = _extract_many([p for pair in tw_tables for p in pair])
en_shape = {}
for twp, enp in tw_tables:
    a = _tbl_bytes.get(enp)
    if a is None:
        en_shape[enp] = None
        continue
    ra = struct.unpack_from("<I", a)[0]
    wa = (a.find(b"\xbb" * 8) - 4) // max(ra, 1)
    en_shape[enp] = (ra, wa)
for twp, enp in tw_tables:
    sh = en_shape.get(enp)
    b = _tbl_bytes.get(twp)
    if sh is None or b is None:
        log("SKIP table (not stored locally):", enp); continue
    ra, wa = sh
    rb = struct.unpack_from("<I", b)[0]
    wb = (b.find(b"\xbb" * 8) - 4) // max(rb, 1)
    if not (ra == rb and wa == wb):
        # after a game update the translation of a table may lag behind: keep English for it, never break it
        log("SKIP table (shape differs en=%d/%d tw=%d/%d):" % (ra, wa, rb, wb), enp); continue
    patched[enp] = b
del _tbl_bytes
log("tables:", len(patched))

# 2. uisettings fonts
en_ui = st.get("metadata/ui/uisettings.xml").decode("utf-16le")
tw_ui = st.get("metadata/ui/uisettings.traditional chinese.xml").decode("utf-16le")
# 1:1 with the official Traditional Chinese mode: the tw file is an overlay that inherits the English
# file; merge it scope by scope (root onto root, <Props id=X> onto <Props id=X>), like the game does.
import uimerge
if uimerge.validate(en_ui):
    sys.exit("ABORT: the official English UISettings.xml does not pass the font check (format changed?)")
new_ui, n_rep, n_ins, n_unpl = uimerge.merge(en_ui, tw_ui)
if SC_MODE:
    # Register bundled Noto Sans SC (Regular or SemiBold) and keep Noto Sans CJK TC as fallback.
    sc_font_file = "Art/2DArt/Fonts/NotoSansSC-SemiBold.ttf" if FONT_BOLD and st.get("art/2dart/fonts/notosanssc-semibold.ttf") is not None else "Art/2DArt/Fonts/NotoSansSC-Regular.ttf"
    if 'id="NotoSansSC"' not in new_ui:
        inst_sc = f'<InstalledFont id="NotoSansSC"       \t\t\t\ttypeface="Noto Sans SC"                         \t\t\tvalue="{sc_font_file}"/>'
        if 'id="NotoSansCJKTC"' in new_ui:
            new_ui = re.sub(
                r'(<InstalledFont\b[^>]*\bid="NotoSansCJKTC"[^>]*/>)',
                r'\1\r\n\t' + inst_sc,
                new_ui,
                count=1,
            )
        else:
            new_ui = re.sub(
                r'(<FallbackFont\b)',
                inst_sc + r'\r\n\t\1',
                new_ui,
                count=1,
            )
    new_ui = re.sub(
        r'(<FallbackFont\b[^>]*\bid="(?:CJK|Any)"[^>]*\bfonts=")([^"]*)(")',
        lambda m: m.group(0) if "Noto Sans SC" in m.group(2) else f'{m.group(1)}Noto Sans SC,{m.group(2)}{m.group(3)}',
        new_ui,
    )
    new_ui = re.sub(
        r'(<Font\b[^>]*\btypeface=")Noto Sans CJK TC(")',
        r'\1Noto Sans SC\2',
        new_ui,
    )
    # The official TW overlay does not override the Quest Tracker fonts, leaving them at small English sizes.
    qf = QUEST_FONT_SIZES[QUEST_FONT]
    if qf is not None:
        new_ui = re.sub(
            r'(<Font\b[^>]*\bid="QuestDisplayTitleMKB"[^>]*\bsize=")\d+(")',
            rf'\g<1>{qf[0]}\2',
            new_ui,
            count=1,
        )
        new_ui = re.sub(
            r'(<Font\b[^>]*\bid="QuestDisplayInfoMKB"[^>]*\bsize=")\d+(")',
            rf'\g<1>{qf[1]}\2',
            new_ui,
            count=1,
        )
problems = uimerge.validate(new_ui)
if problems or n_unpl:
    sys.exit("ABORT: merged UISettings.xml would crash the game: %s unplaced=%d" % (problems[:3], n_unpl))
if not new_ui.startswith("﻿"):
    new_ui = "﻿" + new_ui if en_ui.startswith("﻿") else new_ui
patched["metadata/ui/uisettings.xml"] = new_ui.encode("utf-16le")
log("uisettings: official tw overlay merged (%d replaced, %d blocks inserted, font=%s, questFont=%s), font check OK" % (n_rep, n_ins, ("Noto Sans SC SemiBold" if FONT_BOLD else "Noto Sans SC") if SC_MODE else "Noto Sans CJK TC", QUEST_FONT if SC_MODE else "std"))

# 3. stat descriptions
def patch_csd(text):
    lines = text.split("\r\n")
    out, i, n, swapped = [], 0, len(lines), 0
    while i < n:
        line = lines[i]
        if line.startswith("description") and i + 1 < n:
            out.append(line); out.append(lines[i + 1]); i += 2
            j = i
            while j < n and lines[j].startswith("\t"):
                j += 1
            body = lines[i:j]
            k = 0
            while k < len(body) and not body[k].startswith("\tlang \""):
                k += 1
            english, rest = body[:k], body[k:]
            tw = None
            for s in range(len(rest)):
                if rest[s] == '\tlang "Traditional Chinese"':
                    e = s + 1
                    while e < len(rest) and not rest[e].startswith("\tlang \""):
                        e += 1
                    tw = rest[s + 1:e]
                    break
            if tw:
                if SC_MODE:
                    tw = [opencc_t2s.to_simplified(l) for l in tw]
                out.extend(tw); swapped += 1
            else:
                out.extend(english)
            out.extend(rest)
            i = j
        else:
            out.append(line); i += 1
    return "\r\n".join(out), swapped

tot_sw = 0
csd_paths = sorted(
    (p for p in paths if p.lower().startswith("data/statdescriptions/") and p.lower().endswith(".csd")),
    key=st.bundle_index,
)
_csd_bytes = _extract_many(csd_paths)
for p in csd_paths:
    raw = _csd_bytes.get(p)
    if raw is None:
        continue
    t = raw.decode("utf-16le")
    if 'lang "Traditional Chinese"' not in t:
        continue
    nt, sw = patch_csd(t)
    if sw:
        patched[p] = nt.encode("utf-16le"); tot_sw += sw
del _csd_bytes
log("csd files:", sum(1 for p in patched if p.endswith(".csd")), "blocks swapped:", tot_sw)
log("total patched files:", len(patched), "bytes: %.1f MB" % (sum(map(len, patched.values())) / 1e6))

# 4. punctuation fix: the English-mode renderer draws a run that starts with an ASCII char in the
#    Latin font, which lacks full-width punctuation -> boxes. Swap full-width punctuation that directly
#    follows an ASCII char for its half-width form. 1 UTF-16 unit -> 1 unit, so lengths never change.
PUNCT = {"）": ")", "（": "(", "，": ",", "。": ".", "、": ",", "．": ".", "？": "?", "！": "!", "：": ":",
         "；": ";", "－": "-", "「": "“", "」": "”", "《": "«", "》": "»", "　": " "}
PUNCT_RE = re.compile("[" + "".join(re.escape(k) for k in PUNCT) + "]")
CJK = re.compile(r"[㐀-鿿]")

def shown_prev(s, i):
    """character actually displayed before position i, skipping markup: [a|b] {x} <tag>"""
    j = i - 1
    while j >= 0:
        c = s[j]
        if c in "]}":          # [Id|text] / {text}: displayed text ends right before the closer
            j -= 1; continue
        if c == ">":           # <tag> or <<button>>: skip the whole tag
            k = s.rfind("<", 0, j)
            if k < 0:
                return c
            j = k - 1
            while j >= 0 and s[j] == "<":
                j -= 1
            continue
        return c
    return ""

PAIRS = {"（": "）", "「": "」", "《": "》"}
CLOSE_OF = {v: k for k, v in PAIRS.items()}

def fix_text(s):
    if not PUNCT_RE.search(s):
        return s, 0
    out = list(s); n = 0
    for i in range(1, len(out)):
        c = s[i]
        if c in PUNCT and out[i] == c:
            p = shown_prev(s, i)
            if p and "!" <= p <= "~":
                out[i] = PUNCT[c]; n += 1
    # keep bracket pairs matching: if one side was swapped to half-width, swap its partner too
    stack = {k: [] for k in PAIRS}
    for i, c in enumerate(s):
        if c in PAIRS:
            stack[c].append(i)
        elif c in CLOSE_OF and stack[CLOSE_OF[c]]:
            j = stack[CLOSE_OF[c]].pop()
            if (out[i] != s[i]) != (out[j] != s[j]):
                out[i] = PUNCT[s[i]]; out[j] = PUNCT[s[j]]; n += 1
    if not n:
        return s, 0
    return "".join(out), n

def fix_dat(b, is_datcl=False, convert_sc=False):
    sc_cnt = 0
    if convert_sc:
        b, sc_cnt = opencc_t2s.convert_dat_sc(b, is_datcl=is_datcl)
    if is_datcl:
        # UTF-32LE strings decoded as UTF-16LE split into 1-char segments, so fix_text is a no-op;
        # leave .datcl64 bytes untouched beyond OpenCC conversion.
        return b, 0, sc_cnt
    i = b.find(b"\xbb" * 8)
    if i < 0:
        return b, 0, sc_cnt
    head, var = b[:i + 8], b[i + 8:]
    if len(var) % 2:
        var, tail = var[:-1], var[-1:]
    else:
        tail = b""
    s = var.decode("utf-16le", "surrogatepass")
    segs = s.split("\x00"); n = 0
    for k, seg in enumerate(segs):
        if CJK.search(seg) and all((c >= " " or c in "\n\r\t") and not ("\ud800" <= c <= "\udfff") for c in seg):
            segs[k], c = fix_text(seg); n += c
    ns = "\x00".join(segs)
    nb = ns.encode("utf-16le", "surrogatepass")
    assert len(nb) == len(var)
    return head + nb + tail, n, sc_cnt

def mark_main_quests(b, is_datcl=False, prefix="★★"):
    """Safely prepend prefix (e.g. '★★') to type=0 (main) quest titles in quest.datc64/datcl64
    by appending new null-terminated strings to the end of var and updating only row[12:20].
    All existing var bytes and other pointers remain untouched.
    """
    mi = b.find(b"\xbb" * 8)
    if mi < 4:
        return b, 0
    rows = struct.unpack_from("<I", b, 0)[0]
    if rows <= 0 or (mi - 4) % rows != 0:
        return b, 0
    width = (mi - 4) // rows
    if width < 40:
        return b, 0
    enc = "utf-32le" if is_datcl else "utf-16le"
    step = 4 if is_datcl else 2
    term = b"\x00" * step
    head = bytearray(b[:mi + 8])
    var = bytearray(b[mi + 8:])
    if len(var) % step != 0:
        return b, 0

    def read_str(ptr):
        if ptr < 8:
            return None
        off = ptr - 8
        if off < 0 or off >= len(var) or off % step != 0:
            return None
        end = off
        while end + step <= len(var) and var[end:end + step] != term:
            end += step
        if end + step > len(var):
            return None
        return var[off:end].decode(enc, "ignore")

    # Guard against schema changes in future game updates
    for r in range(rows):
        ro = 4 + r * width
        if read_str(struct.unpack_from("<Q", head, ro)[0]) is None:
            return b, 0
        if read_str(struct.unpack_from("<Q", head, ro + 12)[0]) is None:
            return b, 0
        if head[ro + 33] > 16:
            return b, 0

    remap = {}
    marked = 0
    pad = b"\x00" * (step * 2)  # match double-null terminator padding
    for r in range(rows):
        ro = 4 + r * width
        if head[ro + 33] != 0:
            continue
        old_ptr = struct.unpack_from("<Q", head, ro + 12)[0]
        if old_ptr in remap:
            struct.pack_into("<Q", head, ro + 12, remap[old_ptr])
            marked += 1
            continue
        name = read_str(old_ptr)
        if not name or name.startswith(("WIP", "[DNT]", prefix)):
            continue
        new_ptr = len(var) + 8
        var.extend((prefix + name).encode(enc))
        var.extend(pad)
        remap[old_ptr] = new_ptr
        struct.pack_into("<Q", head, ro + 12, new_ptr)
        marked += 1
    return bytes(head) + bytes(var), marked

tot_p = 0
tot_sc = 0
tot_mq = 0
for path in list(patched):
    data = patched[path]
    if path.endswith(".csd"):
        t, c = fix_text(data.decode("utf-16le"))
        nd = t.encode("utf-16le")
    elif path.endswith((".datc64", ".datcl64")):
        is_datcl = path.lower().endswith(".datcl64")
        nd, c, scc = fix_dat(data, is_datcl=is_datcl, convert_sc=SC_MODE)
        tot_sc += scc
        if SC_MODE and MARK_MAIN_QUESTS and path.lower() in ("data/balance/quest.datc64", "data/balance/quest.datcl64"):
            nd, mq = mark_main_quests(nd, is_datcl=is_datcl)
            tot_mq += mq
            patched[path] = nd; tot_p += c
            continue
    else:
        continue
    assert len(nd) == len(data)
    patched[path] = nd; tot_p += c
if SC_MODE:
    log("opencc t2s chars converted in tables:", tot_sc, "(glossary=%s)" % ("on" if USE_GLOSSARY else "off"))
    if MARK_MAIN_QUESTS:
        log("main quests marked with ★★:", tot_mq)
    else:
        log("main quest ★★ marking: off")
log("punctuation swapped after ASCII:", tot_p)

# ---------------- build new host bundle ----------------
# locate positions in index (only capture file_pos for the patched hashes instead of building a 4.9M dict)
p = 0
nb = struct.unpack_from("<I", idx, p)[0]; p += 4
bundle_pos = {}
for bi in range(nb):
    nl = struct.unpack_from("<I", idx, p)[0]; p += 4
    name = bytes(idx[p:p + nl]).decode("utf-8", "replace"); p += nl
    bundle_pos[name] = (bi, p); p += 4
nf = struct.unpack_from("<I", idx, p)[0]; p += 4
patched_hashes = {poeget.murmur64a(path.lower().encode()): path for path in patched}
file_pos = {}
fstart = p
fend = fstart + nf * 20
for pos_rel, (h, _, _, _) in enumerate(struct.iter_unpack("<QIII", memoryview(idx)[fstart:fend])):
    if h in patched_hashes:
        file_pos[h] = fstart + pos_rel * 20

if HOST_BUNDLE not in bundle_pos or st.g.find("Bundles2/" + HOST_BUNDLE + ".bundle.bin") is None:
    # pick the smallest locally stored bundle that already holds one of the files we patch
    cands = set()
    for path in patched:
        bi_ = st.files[poeget.murmur64a(path.lower().encode())][0]
        cands.add(st.bundles[bi_][0])
    cands = [c for c in cands if st.g.find("Bundles2/" + c + ".bundle.bin") is not None]
    HOST_BUNDLE = min(cands, key=lambda c: bundle_pos[c] and st.bundles[bundle_pos[c][0]][1])
log("host bundle:", HOST_BUNDLE)
host_bi, host_size_pos = bundle_pos[HOST_BUNDLE]
host_data = bytearray(poeidx.decompress_bundle(st.g.read_file("Bundles2/" + HOST_BUNDLE + ".bundle.bin")))
assert struct.unpack_from("<I", idx, host_size_pos)[0] == len(host_data)
for path, data in sorted(patched.items()):
    h = poeget.murmur64a(path.lower().encode())
    fp = file_pos[h]
    off = len(host_data)
    host_data += data
    struct.pack_into("<III", idx, fp + 8, host_bi, off, len(data))
struct.pack_into("<I", idx, host_size_pos, len(host_data))
log("host bundle uncompressed: %.1f MB" % (len(host_data) / 1e6))

def raw_bundle(data, gran=262144):
    blocks = [data[i:i + gran] for i in range(0, len(data), gran)] or [b""]
    chunks = [b"\xcc\x06" + bytes(b) for b in blocks]
    sizes = [len(c) for c in chunks]
    head = struct.pack("<IIQQII4I", 8, 1, len(data), sum(sizes), len(chunks), gran, 0, 0, 0, 0) + struct.pack("<%dI" % len(sizes), *sizes)
    return struct.pack("<III", len(data), sum(sizes), len(head)) + head + b"".join(chunks)

new_host = raw_bundle(host_data)
new_index = raw_bundle(idx)
assert poeidx.decompress_bundle(new_host) == bytes(host_data)
assert poeidx.decompress_bundle(new_index) == bytes(idx)
log("built raw bundles: host %.1f MB, index %.1f MB" % (len(new_host) / 1e6, len(new_index) / 1e6))

targets = {"Bundles2/" + HOST_BUNDLE + ".bundle.bin": new_host, "Bundles2/_.index.bin": new_index}

if STEAM_MODE:
    # ---------------- Steam write phase (staging directory only) ----------------
    os.makedirs(TARGET, exist_ok=True)
    for rel, data in targets.items():
        dst = os.path.join(TARGET, *rel.split("/"))
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        with open(dst, "wb") as wf:
            wf.write(data)
            wf.flush()
            os.fsync(wf.fileno())
        log("staged", rel, "size", len(data))
    manifest = {
        "host_bundle": HOST_BUNDLE,
        "files": list(targets.keys()),
        "lang": "zhs" if SC_MODE else "zh",
    }
    mpath = os.path.join(TARGET, "manifest.json")
    with open(mpath, "w", encoding="utf-8") as mf:
        json.dump(manifest, mf, ensure_ascii=False, indent=2)
        mf.flush()
        os.fsync(mf.fileno())
    log("done; staged %d files in %s" % (len(targets), TARGET))
    sys.exit(0)

# ---------------- GGPK write phase (r+b, append + pointer/hash updates) ----------------
g = st.g
def chain(path):
    """returns list of (record dict) from root to target, each with entry position in parent"""
    recs = []
    o = g.root
    for part in path.split("/"):
        r = rec(o)
        recs.append(r)
        for ei, (nh, co) in enumerate(r["ents"]):
            if rec(co)["name"].lower() == part.lower():
                r["sel"] = ei; o = co; break
        else:
            raise KeyError(part)
    recs.append(rec(o))
    return recs

def rec(o):
    f = g.f
    f.seek(o)
    l, t, nl = struct.unpack("<I4sI", f.read(12))
    cnt = struct.unpack("<I", f.read(4))[0] if t == b"PDIR" else 0
    hpos = f.tell(); h = f.read(32)
    name_b = f.read(nl * 4)
    d = dict(o=o, len=l, t=t, nl=nl, hpos=hpos, hash=h, name_b=name_b, name=name_b.decode("utf-32le").rstrip("\0"))
    if t == b"PDIR":
        d["ents_pos"] = f.tell()
        d["ents"] = [struct.unpack("<iQ", f.read(12)) for _ in range(cnt)]
    return d

chains = {k: chain(k) for k in targets}

wf = open(TARGET, "r+b")
wf.seek(0, 2)
end = wf.tell()
log("ggpk size before:", end)
new_offsets = {}
for k, data in targets.items():
    old = chains[k][-1]
    assert old["t"] == b"FILE"
    hdr_len = 12 + 32 + old["nl"] * 4
    rec_bytes = struct.pack("<I4sI", hdr_len + len(data), b"FILE", old["nl"]) + hashlib.sha256(data).digest() + old["name_b"] + data
    wf.seek(0, 2); pos = wf.tell()
    wf.write(rec_bytes)
    new_offsets[k] = pos
    parent = chains[k][-2]
    ep = parent["ents_pos"] + 12 * parent["sel"] + 4
    wf.seek(ep); wf.write(struct.pack("<Q", pos))
    log("wrote", k, "at", pos, "size", len(rec_bytes))
wf.flush(); os.fsync(wf.fileno())

# recompute directory hashes bottom-up along every touched chain
def reread(o):
    g.f = open(TARGET, "rb")
    return rec(o)
dirs = {}
for k in targets:
    for depth, r in enumerate(chains[k][:-1]):
        dirs[r["o"]] = depth
for o in sorted(dirs, key=lambda x: -dirs[x]):
    r = reread(o)
    kid_hashes = b"".join(reread(co)["hash"] for _, co in r["ents"])
    nh = hashlib.sha256(kid_hashes).digest()
    wf.seek(r["hpos"]); wf.write(nh); wf.flush()
    log("rehashed dir", repr(r["name"]) or "<root>")
os.fsync(wf.fileno())
wf.close()
log("done; ggpk size after:", os.path.getsize(TARGET))
