# Read-only verification of a patched ggpk or Steam staging directory against the untouched backup.
import sys, os, struct, re, random, hashlib, json
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import poeidx, poeget

STEAM_MODE = False
if len(sys.argv) >= 4 and sys.argv[1] == "--steam":
    STEAM_MODE = True
    GAME_DIR = sys.argv[2]
    STAGING = sys.argv[3]
    BAK = sys.argv[4] if len(sys.argv) >= 5 and sys.argv[4] else None
    new = poeget.Store(GAME_DIR, overlay=STAGING)
    old = poeget.Store(GAME_DIR, overlay=BAK)
else:
    PT, BAK = sys.argv[1], sys.argv[2]
    new, old = poeget.Store(PT), poeget.Store(BAK)
ok = True
def check(cond, msg):
    global ok
    print(("PASS " if cond else "FAIL ") + msg); ok &= bool(cond)

check(new.paths == old.paths, "path list identical (%d paths)" % len(new.paths))
check(len(new.files) == len(old.files), "file count identical (%d)" % len(new.files))

TW = "data/balance/traditional chinese/"
tw = [p for p in old.paths if p.lower().startswith(TW)]
PUNCT_OK = {("）", ")"), ("（", "("), ("，", ","), ("。", "."), ("、", ","), ("．", "."), ("？", "?"), ("！", "!"),
            ("：", ":"), ("；", ";"), ("－", "-"), ("「", "“"), ("」", "”"), ("《", "«"), ("》", "»"), ("　", " ")}
bad = []; ndiff = 0
for p in tw:
    a, c = old.get(p), new.get("data/balance/" + p[len(TW):])
    if a == c:
        continue
    if len(a) != len(c):
        bad.append(p); continue
    i = a.find(b"\xbb" * 8)
    if a[:i + 8] != c[:i + 8]:
        bad.append(p); continue
    for k in range(i + 8, len(a) - 1, 2):
        if a[k:k + 2] != c[k:k + 2]:
            pair = (a[k:k + 2].decode("utf-16le", "replace"), c[k:k + 2].decode("utf-16le", "replace"))
            if pair not in PUNCT_OK and ((k - i - 8) % 2 == 0):
                bad.append((p, pair)); break
            ndiff += 1
check(not bad, "all %d english tables hold the traditional chinese tables (row data identical; %d punctuation swaps only)" % (len(tw), ndiff))
if bad: print("     ", bad[:5])
bad = [p for p in tw if new.get(p) != old.get(p)]
check(not bad, "traditional chinese tables themselves unchanged")

b = new.get("data/balance/baseitemtypes.datc64")
s = b[b.find(b"\xbb" * 8) + 8:].decode("utf-16le", "ignore")
print("     baseitemtypes sample:", [t for t in s.split("\x00") if re.search(r"[一-鿿]", t)][:6])
b = new.get("data/balance/clientstrings.datc64")
s = b[b.find(b"\xbb" * 8) + 8:].decode("utf-16le", "ignore")
print("     clientstrings sample:", [t for t in s.split("\x00") if re.search(r"[一-鿿]", t)][:6])

ui = new.get("metadata/ui/uisettings.xml").decode("utf-16le")
check(ui.startswith("﻿<?xml") and ui.count("Noto Sans CJK TC") >= 26, "uisettings.xml valid header, CJK TC font refs: %d" % ui.count("Noto Sans CJK TC"))
check(len(ui) > 0.9 * len(old.get("metadata/ui/uisettings.xml").decode("utf-16le")), "uisettings.xml kept the rest of its content")
import uimerge
probs = uimerge.validate(ui)
check(not probs, "uisettings.xml passes the game's font-inheritance rule (the check the crash failed)" + ("" if not probs else ": %s" % probs[:2]))

t = new.get("data/statdescriptions/gem_stat_descriptions.csd").decode("utf-16le")
i = t.find("description\r\n"); seg = t[i:i + 300]
print("     gem_stat_descriptions first block:", repr(seg[:220]))
check(re.search(r"[一-鿿]", seg.split('\tlang "')[0]) is not None, "csd default text is now Chinese")
check(t.count("\tlang \"") == old.get("data/statdescriptions/gem_stat_descriptions.csd").decode("utf-16le").count("\tlang \""), "csd other language sections preserved")

# random sample of untouched files must be byte-identical
patched_set = set()
for p in old.paths:
    pl = p.lower()
    if pl.startswith("data/balance/") and pl.count("/") == 2 and ("data/balance/traditional chinese/" + pl.split("/")[-1]) in {q.lower() for q in tw[:0]}:
        pass
random.seed(1)
sample = [p for p in random.sample(old.paths, 1500) if not p.lower().startswith(("data/", "metadata/ui/uisettings.xml"))][:1200]
diff, skipped, compared = [], [], []
for p in sorted(sample, key=lambda x: old.files[poeget.murmur64a(x.lower().encode())][0] if poeget.murmur64a(x.lower().encode()) in old.files else 0):
    try:
        a = old.get(p)
    except TypeError:
        a = None
    if a is None:
        skipped.append(p); continue
    c = new.get(p)
    if a != c:
        diff.append(p)
    compared.append(p)
check(not diff and len(compared) >= 100, "%d random untouched files byte-identical to backup (%d skipped: bundle not stored locally)" % (len(compared), len(skipped)))

if STEAM_MODE:
    mpath = os.path.join(STAGING, "manifest.json")
    check(os.path.isfile(mpath), "staging manifest.json present")
    if os.path.isfile(mpath):
        manifest = json.load(open(mpath, "r", encoding="utf-8"))
        files_list = manifest.get("files", [])
        check(len(files_list) == 2, "staging manifest lists %d files" % len(files_list))
        for rel in files_list:
            fp = os.path.join(STAGING, *rel.split("/"))
            exists = os.path.isfile(fp)
            check(exists, "%s exists in staging" % rel)
            if exists:
                raw = open(fp, "rb").read()
                dec = poeidx.decompress_bundle(raw)
                check(len(dec) > 0, "%s decompresses cleanly (%.1f MB -> %.1f MB)" % (rel, len(raw) / 1e6, len(dec) / 1e6))
else:
    # directory hashes along the root
    g = new.g
    def rec(o):
        f = g.f; f.seek(o)
        l, t_, nl = struct.unpack("<I4sI", f.read(12))
        cnt = struct.unpack("<I", f.read(4))[0] if t_ == b"PDIR" else 0
        h = f.read(32); f.read(nl * 4)
        if t_ == b"PDIR":
            return t_, h, [struct.unpack("<iQ", f.read(12))[1] for _ in range(cnt)], None
        return t_, h, None, (f.tell(), o + l - f.tell())
    def dir_ok(o):
        t_, h, kids, _ = rec(o)
        return hashlib.sha256(b"".join(rec(k)[1] for k in kids)).digest() == h
    check(dir_ok(g.root), "root directory hash consistent")
    # the bundle that received the patched files: ask the new index, its folder number changes between game versions
    host = "Bundles2/" + new.bundles[new.files[poeget.murmur64a(b"data/statdescriptions/gem_stat_descriptions.csd")][0]][0] + ".bundle.bin"
    parts = host.split("/")[:-1]
    for path in ["/".join(parts[:i]) for i in range(1, len(parts) + 1)]:
        o = g.root; found = True
        for part in path.split("/"):
            for k in rec(o)[2]:
                g.f.seek(k); l, t_, nl = struct.unpack("<I4sI", g.f.read(12))
                if t_ == b"PDIR": g.f.read(4)
                g.f.read(32)
                if g.f.read(nl * 4).decode("utf-32le").rstrip("\0").lower() == part.lower():
                    o = k; break
            else:
                found = False; break
        check(found and dir_ok(o), path + " directory hash consistent")
    for fp in ["Bundles2/_.index.bin", host]:
        hit = g.find(fp)
        check(hit is not None, fp + " present")
        if hit is None: continue
        off, size = hit[2]
        print("     %s stored at %d, %.1f MB" % (fp, off, size / 1e6))
print("OVERALL:", "PASS" if ok else "FAIL")
