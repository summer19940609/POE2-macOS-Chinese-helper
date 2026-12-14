# Traditional Chinese patch for PoE2 Mac Content.ggpk (GGPK v4) and Steam Bundles2/.
# SAFETY: only writes to a path ending in ".patchtest". Refuses anything else.
import sys, os, struct, re, hashlib, time, json
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import poeidx, poeget

STEAM_MODE = False
SOURCE_OVERLAY = None
if len(sys.argv) >= 4 and sys.argv[1] == "--steam":
    STEAM_MODE = True
    GAME_DIR = sys.argv[2]
    TARGET = sys.argv[3]
    SOURCE_OVERLAY = sys.argv[4] if len(sys.argv) >= 5 and sys.argv[4] else None
    if not os.path.isdir(GAME_DIR):
        sys.exit("refusing: steam game directory not found: " + GAME_DIR)
else:
    TARGET = sys.argv[1]

if not TARGET.endswith(".patchtest"):
    sys.exit("refusing: target must end with .patchtest")
HOST_BUNDLE = "Folders/data/36/statdescriptions"
TW = "data/balance/traditional chinese/"
t0 = time.time()
def log(*a): print("[%5.1fs]" % (time.time() - t0), *a, flush=True)

# ---------------- read phase (rb) ----------------
st = poeget.Store(GAME_DIR, overlay=SOURCE_OVERLAY) if STEAM_MODE else poeget.Store(TARGET)
paths = st.paths
idx_raw = st.g.read_file("Bundles2/_.index.bin")
idx = bytearray(poeidx.decompress_bundle(idx_raw))
log("index", len(idx), "bytes")

patched = {}  # english path -> new bytes

# 1. tables
for twp in sorted(p for p in paths if p.lower().startswith(TW)):
    enp = "data/balance/" + twp[len(TW):]
    a, b = st.get(enp), st.get(twp)
    if a is None or b is None:
        log("SKIP table (not stored locally):", enp); continue
    ra, rb = struct.unpack_from("<I", a)[0], struct.unpack_from("<I", b)[0]
    wa, wb = (a.find(b"\xbb" * 8) - 4) // max(ra, 1), (b.find(b"\xbb" * 8) - 4) // max(rb, 1)
    if not (ra == rb and wa == wb):
        # after a game update the translation of a table may lag behind: keep English for it, never break it
        log("SKIP table (shape differs en=%d/%d tw=%d/%d):" % (ra, wa, rb, wb), enp); continue
    patched[enp] = b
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
problems = uimerge.validate(new_ui)
if problems or n_unpl:
    sys.exit("ABORT: merged UISettings.xml would crash the game: %s unplaced=%d" % (problems[:3], n_unpl))
if not new_ui.startswith("﻿"):
    new_ui = "﻿" + new_ui if en_ui.startswith("﻿") else new_ui
patched["metadata/ui/uisettings.xml"] = new_ui.encode("utf-16le")
log("uisettings: official tw overlay merged (%d replaced, %d blocks inserted), font check OK" % (n_rep, n_ins))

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
                out.extend(tw); swapped += 1
            else:
                out.extend(english)
            out.extend(rest)
            i = j
        else:
            out.append(line); i += 1
    return "\r\n".join(out), swapped

tot_sw = 0
for p in sorted(p for p in paths if p.lower().startswith("data/statdescriptions/") and p.lower().endswith(".csd")):
    raw = st.get(p)
    t = raw.decode("utf-16le")
    if 'lang "Traditional Chinese"' not in t:
        continue
    nt, sw = patch_csd(t)
    if sw:
        patched[p] = nt.encode("utf-16le"); tot_sw += sw
log("csd files:", sum(1 for p in patched if p.endswith(".csd")), "blocks swapped:", tot_sw)
log("total patched files:", len(patched), "bytes: %.1f MB" % (sum(map(len, patched.values())) / 1e6))

# 4. punctuation fix: the English-mode renderer draws a run that starts with an ASCII char in the
#    Latin font, which lacks full-width punctuation -> boxes. Swap full-width punctuation that directly
#    follows an ASCII char for its half-width form. 1 UTF-16 unit -> 1 unit, so lengths never change.
PUNCT = {"）": ")", "（": "(", "，": ",", "。": ".", "、": ",", "．": ".", "？": "?", "！": "!", "：": ":",
         "；": ";", "－": "-", "「": "“", "」": "”", "《": "«", "》": "»", "　": " "}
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
    out = list(s); n = 0
    for i in range(1, len(out)):
        if s[i] in PUNCT and out[i] == s[i]:
            p = shown_prev(s, i)
            if p and "!" <= p <= "~":
                out[i] = PUNCT[s[i]]; n += 1
    # keep bracket pairs matching: if one side was swapped to half-width, swap its partner too
    stack = {k: [] for k in PAIRS}
    for i, c in enumerate(s):
        if c in PAIRS:
            stack[c].append(i)
        elif c in CLOSE_OF and stack[CLOSE_OF[c]]:
            j = stack[CLOSE_OF[c]].pop()
            if (out[i] != s[i]) != (out[j] != s[j]):
                out[i] = PUNCT[s[i]]; out[j] = PUNCT[s[j]]; n += 1
    return "".join(out), n

def fix_dat(b):
    i = b.find(b"\xbb" * 8)
    if i < 0:
        return b, 0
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
    return head + nb + tail, n

tot_p = 0
for path in list(patched):
    data = patched[path]
    if path.endswith(".csd"):
        t, c = fix_text(data.decode("utf-16le"))
        nd = t.encode("utf-16le")
    elif path.endswith((".datc64", ".datcl64")):
        nd, c = fix_dat(data)
    else:
        continue
    assert len(nd) == len(data)
    patched[path] = nd; tot_p += c
log("punctuation swapped after ASCII:", tot_p)

# ---------------- build new host bundle ----------------
# locate positions in index
p = 0
def u32():
    global p
    v = struct.unpack_from("<I", idx, p)[0]; p += 4; return v
bundle_pos = {}
nb = u32()
for bi in range(nb):
    nl = u32(); name = bytes(idx[p:p + nl]).decode("utf-8", "replace"); p += nl
    bundle_pos[name] = (bi, p); p += 4
nf = u32()
file_pos = {}
for _ in range(nf):
    h = struct.unpack_from("<Q", idx, p)[0]; file_pos[h] = p; p += 20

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
