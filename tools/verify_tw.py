# Read-only verification of a patched ggpk or Steam staging directory against the untouched backup.
import sys, os, struct, re, random, hashlib, json
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import poeidx, poeget

_args = sys.argv[1:]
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
MARK_MAIN_QUESTS = True
if _take_flag("--no-mark-main-quests"):
    MARK_MAIN_QUESTS = False
if _take_flag("--mark-main-quests"):
    MARK_MAIN_QUESTS = True
USE_GLOSSARY = _take_flag("--poe2-glossary")
QUEST_FONT = _take_opt("--quest-font", "large")
QUEST_FONT_SIZES = {"std": None, "large": (38, 36), "xl": (42, 38)}
if SC_MODE:
    import opencc_t2s
    if USE_GLOSSARY:
        opencc_t2s.set_glossary(True)

STEAM_MODE = False
if len(_args) >= 3 and _args[0] == "--steam":
    STEAM_MODE = True
    GAME_DIR = _args[1]
    STAGING = _args[2]
    BAK = _args[3] if len(_args) >= 4 and _args[3] else None
    new = poeget.Store(GAME_DIR, overlay=STAGING)
    old = poeget.Store(GAME_DIR, overlay=BAK)
else:
    PT, BAK = _args[0], _args[1]
    new, old = poeget.Store(PT), poeget.Store(BAK)
ok = True
def check(cond, msg):
    global ok
    print(("PASS " if cond else "FAIL ") + msg, flush=True); ok &= bool(cond)

check(new.paths == old.paths, "path list identical (%d paths)" % len(new.paths))
check(len(new.files) == len(old.files), "file count identical (%d)" % len(new.files))

TW = "data/balance/traditional chinese/"
tw = [p for p in old.paths if p.lower().startswith(TW)]
PUNCT_OK = {("）", ")"), ("（", "("), ("，", ","), ("。", "."), ("、", ","), ("．", "."), ("？", "?"), ("！", "!"),
            ("：", ":"), ("；", ";"), ("－", "-"), ("「", "“"), ("」", "”"), ("《", "«"), ("》", "»"), ("　", " ")}
CJK = re.compile(r"[㐀-鿿]")

def _expected_table(raw, is_datcl=False):
    if not SC_MODE:
        return raw
    nb, _ = opencc_t2s.convert_dat_sc(raw, is_datcl=is_datcl)
    return nb

bad = []; bad_tw = []; bad_ptr = []; ndiff = 0; mq_ok = True; mq_counts = []
# Single bundle-sorted pass over TW tables avoids repeated Kraken decompression of the same bundles
tw_sorted = sorted(tw, key=old.bundle_index)
CHUNK = 4096
for p in tw_sorted:
    is_datcl = p.lower().endswith(".datcl64")
    en_path = "data/balance/" + p[len(TW):]
    orig_tw = old.get(p)
    if new.get(p) != orig_tw:
        bad_tw.append(p)
    a, c = _expected_table(orig_tw, is_datcl=is_datcl), new.get(en_path)
    # In SC mode, quest.datc64/datcl64 intentionally appends "★★"-prefixed titles for type=0 main quests
    if SC_MODE and MARK_MAIN_QUESTS and en_path.lower() in ("data/balance/quest.datc64", "data/balance/quest.datcl64"):
        mi = a.find(b"\xbb" * 8)
        rows = struct.unpack_from("<I", a, 0)[0]
        width = (mi - 4) // rows
        step = 4 if is_datcl else 2
        enc = "utf-32le" if is_datcl else "utf-16le"
        term = b"\x00" * step
        if len(c) < len(a) or c[mi + 8:len(a)] != a[mi + 8:]:
            bad.append((p, "quest_var_modified"))
            mq_ok = False
            continue
        def _qstr(buf, ptr):
            off = mi + 8 + ptr - 8
            if ptr < 8 or off < mi + 8 or off >= len(buf):
                return None
            end = off
            while end + step <= len(buf) and buf[end:end + step] != term:
                end += step
            return buf[off:end].decode(enc, "ignore")
        cnt = 0
        for r in range(rows):
            ro = 4 + r * width
            if c[ro:ro + 12] != a[ro:ro + 12] or c[ro + 20:ro + width] != a[ro + 20:ro + width]:
                bad.append((p, f"quest_row_{r}_other_col_changed")); mq_ok = False; break
            old_ptr = struct.unpack_from("<Q", a, ro + 12)[0]
            new_ptr = struct.unpack_from("<Q", c, ro + 12)[0]
            old_name = _qstr(a, old_ptr)
            if c[ro + 33] == 0 and old_name and not old_name.startswith(("WIP", "[DNT]", "★★")):
                new_name = _qstr(c, new_ptr)
                if new_name != "★★" + old_name:
                    bad.append((p, f"quest_row_{r}_bad_mark", old_name, new_name)); mq_ok = False; break
                cnt += 1
            elif new_ptr != old_ptr:
                bad.append((p, f"quest_row_{r}_unexpected_ptr_change")); mq_ok = False; break
        mq_counts.append((en_path.split("/")[-1], cnt))
        continue
    # Independent binary-pointer safety check against orig_tw (SC mode):
    if SC_MODE and orig_tw != c and len(orig_tw) == len(c):
        mi = orig_tw.find(b"\xbb" * 8)
        if mi >= 0:
            vstart = mi + 8
            vlimit = len(orig_tw) - 1
            vpos = vstart
            while vpos < vlimit:
                vend = min(vpos + CHUNK, vlimit)
                if (vend - vstart) % 2:
                    vend += 1
                if orig_tw[vpos:vend] == c[vpos:vend]:
                    vpos = vend
                    continue
                for k in range(vpos, min(vend, vlimit), 2):
                    if orig_tw[k:k + 2] != c[k:k + 2]:
                        if is_datcl:
                            # Never touch a lone uint32/uint64 unit [val, 0] surrounded by zero uint32 words.
                            if (k - vstart) % 4 != 0:
                                bad_ptr.append((p, k - vstart, "unaligned_u32"))
                            else:
                                prev_zero = (k - 4 < vstart) or (orig_tw[k - 4:k] == b"\x00\x00\x00\x00")
                                next_zero = (k + 8 > len(orig_tw)) or (orig_tw[k + 4:k + 8] == b"\x00\x00\x00\x00")
                                if prev_zero and next_zero:
                                    bad_ptr.append((p, k - vstart, "datcl_lone_u32_or_u64"))
                        else:
                            # Never touch a lone uint64 < 65536 ([lo16, 0, 0, 0]) or uint64 < 16MB ([lo16, hi16, 0, 0])
                            # starting at a string/field boundary (preceded by 0x0000 or at vstart).
                            prev_zero = (k - 2 < vstart) or (orig_tw[k - 2:k] == b"\x00\x00")
                            if prev_zero and k + 8 <= len(orig_tw) and orig_tw[k + 2:k + 8] == b"\x00\x00\x00\x00\x00\x00":
                                bad_ptr.append((p, k - vstart, "datc_u64_lo16"))
                            elif prev_zero and k + 8 <= len(orig_tw) and orig_tw[k + 3:k + 8] == b"\x00\x00\x00\x00\x00":
                                bad_ptr.append((p, k - vstart, "datc_u64_lo24"))
                vpos = vend
    if a == c:
        continue
    if len(a) != len(c):
        bad.append(p); continue
    i = a.find(b"\xbb" * 8)
    if a[:i + 8] != c[:i + 8]:
        bad.append(p); continue
    start = i + 8
    limit = len(a) - 1
    pos = start
    while pos < limit:
        end = min(pos + CHUNK, limit)
        # Keep 2-byte alignment
        if (end - start) % 2:
            end += 1
        if a[pos:end] == c[pos:end]:
            pos = end
            continue
        for k in range(pos, min(end, limit), 2):
            if a[k:k + 2] != c[k:k + 2]:
                pair = (a[k:k + 2].decode("utf-16le", "replace"), c[k:k + 2].decode("utf-16le", "replace"))
                if pair not in PUNCT_OK and ((k - start) % 2 == 0):
                    bad.append((p, pair)); pos = limit; break
                ndiff += 1
        pos = end
label = "simplified chinese (OpenCC T2S)" if SC_MODE else "traditional chinese"
check(not bad, "all %d english tables hold the %s tables (row data identical; %d punctuation swaps only)" % (len(tw), label, ndiff))
if bad: print("     ", bad[:5], flush=True)
if SC_MODE:
    check(not bad_ptr, "0 corrupted uint64/uint32 pointers across all %d tables" % len(tw))
    if bad_ptr: print("     ", bad_ptr[:10], flush=True)
    if MARK_MAIN_QUESTS:
        check(mq_ok and len(mq_counts) == 2 and all(n > 0 for _, n in mq_counts), "main quests marked with ★★ (%s)" % ", ".join("%s=%d" % x for x in mq_counts))
    else:
        check(True, "main quest ★★ marking disabled by option")
check(not bad_tw, "traditional chinese tables themselves unchanged")

b = new.get("data/balance/baseitemtypes.datc64")
s = b[b.find(b"\xbb" * 8) + 8:].decode("utf-16le", "ignore")
print("     baseitemtypes sample:", [t for t in s.split("\x00") if re.search(r"[一-鿿]", t)][:6])
b = new.get("data/balance/clientstrings.datc64")
s = b[b.find(b"\xbb" * 8) + 8:].decode("utf-16le", "ignore")
print("     clientstrings sample:", [t for t in s.split("\x00") if re.search(r"[一-鿿]", t)][:6])

ui = new.get("metadata/ui/uisettings.xml").decode("utf-16le")
if SC_MODE:
    expect_ttf = "NotoSansSC-SemiBold.ttf" if FONT_BOLD else "NotoSansSC-Regular.ttf"
    check(ui.startswith("﻿<?xml") and 'id="NotoSansSC"' in ui and expect_ttf in ui and ui.count('typeface="Noto Sans SC"') >= 26, "uisettings.xml valid header, %s refs: %d" % (expect_ttf, ui.count('typeface="Noto Sans SC"')))
    check('id="NotoSansCJKTC"' in ui and "Noto Sans SC,Noto Sans CJK TC" in ui, "uisettings.xml keeps Noto Sans CJK TC as fallback")
    qf = QUEST_FONT_SIZES.get(QUEST_FONT)
    if qf is not None:
        check(
            re.search(rf'<Font\b[^>]*\bid="QuestDisplayTitleMKB"[^>]*\bsize="{qf[0]}"', ui) is not None
            and re.search(rf'<Font\b[^>]*\bid="QuestDisplayInfoMKB"[^>]*\bsize="{qf[1]}"', ui) is not None,
            "uisettings.xml Quest Tracker fonts set (Title=%d, Info=%d)" % (qf[0], qf[1]),
        )
    else:
        check(True, "uisettings.xml Quest Tracker fonts kept at default size")
else:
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
candidates = [p for p in random.sample(old.paths, 4000) if not p.lower().startswith(("data/", "metadata/ui/uisettings.xml"))]
by_bundle = {}
skipped = 0
for p in candidates:
    bi = old.bundle_index(p)
    if bi < 0:
        skipped += 1; continue
    name = old.bundles[bi][0]
    if old.g.find("Bundles2/" + name + ".bundle.bin") is None:
        skipped += 1; continue
    by_bundle.setdefault(bi, []).append(p)
# Cap unique decompressed bundles to 12 (preferring bundles with more sampled hits)
diff, compared = [], []
chosen_bundles = sorted(by_bundle.keys(), key=lambda bi: -len(by_bundle[bi]))[:12]
chosen_bundles.sort()
for bi in chosen_bundles:
    for p in by_bundle[bi]:
        a = old.get(p)
        if a is None:
            skipped += 1; continue
        c = new.get(p)
        if a != c:
            diff.append(p)
        compared.append(p)
check(not diff and len(compared) >= 10, "%d random untouched files across %d bundles byte-identical to backup (%d skipped: bundle not stored locally)" % (len(compared), len(chosen_bundles), skipped))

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
