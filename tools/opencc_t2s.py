# Pure-Python OpenCC Traditional-to-Simplified converter (Apache-2.0 dictionaries in tools/opencc/).
# Guarantees exact UTF-16LE byte-length preservation so PoE2 .datc64/.datcl64 offsets stay valid.
import os
import re
import struct

_OPENCC_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "opencc")
_CJK = re.compile(r"[\u3400-\u9fff]")


def _u16_len(s):
    return len(s.encode("utf-16le"))


def _load_dict(filename, reverse=False):
    """Load an OpenCC tab-separated dictionary into (phrases, chars) preserving UTF-16LE length."""
    path = os.path.join(_OPENCC_DIR, filename)
    phrases = {}
    chars = {}
    prefer = {}
    with open(path, "r", encoding="utf-8") as f:
        for raw in f:
            line = raw.strip()
            if not line:
                continue
            if line.startswith("#"):
                if "@reverse-prefer:" in line and reverse:
                    toks = line.split("@reverse-prefer:", 1)[1].split()
                    if len(toks) >= 2:
                        prefer[toks[0]] = toks[1]
                continue
            parts = line.split("\t", 1)
            if len(parts) != 2:
                continue
            k, vs = parts[0], parts[1].split()
            if not vs:
                continue
            if reverse:
                for v in vs:
                    if _u16_len(v) != _u16_len(k):
                        continue
                    target = phrases if len(v) > 1 else chars
                    # Prefer explicit @reverse-prefer mapping, otherwise keep first seen
                    if v in prefer:
                        target[v] = prefer[v]
                    elif v not in target:
                        target[v] = k
            else:
                v = vs[0]
                if _u16_len(k) != _u16_len(v):
                    continue
                if len(k) > 1:
                    phrases[k] = v
                else:
                    chars[k] = v
    return phrases, chars


class _Stage:
    def __init__(self, phrases, chars):
        self.phrases = phrases
        self.chars = chars
        self.max_len = max((len(k) for k in phrases), default=1)
        self.first_chars = frozenset(k[0] for k in phrases)
        self.trans = str.maketrans(chars) if chars else None

    def convert(self, s):
        if not self.phrases or self.first_chars.isdisjoint(s):
            return s.translate(self.trans) if self.trans else s
        out = []
        i = 0
        n = len(s)
        ml = self.max_len
        ph = self.phrases
        ch_map = self.chars
        fc = self.first_chars
        while i < n:
            c = s[i]
            if c in fc:
                hit = None
                upper = min(ml, n - i)
                for L in range(upper, 1, -1):
                    sub = s[i:i + L]
                    if sub in ph:
                        hit = ph[sub]
                        i += L
                        break
                if hit is not None:
                    out.append(hit)
                    continue
            out.append(ch_map.get(c, c))
            i += 1
        return "".join(out)


class OpenCCT2S:
    """Two-stage OpenCC converter matching tw2s:
    1. TWVariantsRev (TWVariantsRevPhrases + reversed TWVariants)
    2. TS (TSPhrases + TSCharacters)
    Every rule is filtered to preserve exact UTF-16LE byte length.
    """

    def __init__(self):
        tw_rp, tw_rc = _load_dict("TWVariantsRevPhrases.txt", reverse=False)
        tw_vp, tw_vc = _load_dict("TWVariants.txt", reverse=True)
        # Phrase exceptions override single-char reversals
        merged_tw_p = dict(tw_vp)
        merged_tw_p.update(tw_rp)
        # Ensure @reverse-prefer on single chars stays intact (e.g. 么->幺, 梁->梁)
        merged_tw_c = dict(tw_vc)
        merged_tw_c.update(tw_rc)
        self._tw_rev = _Stage(merged_tw_p, merged_tw_c)

        ts_p, ts_p_c = _load_dict("TSPhrases.txt", reverse=False)
        ts_c_p, ts_c = _load_dict("TSCharacters.txt", reverse=False)
        merged_ts_p = dict(ts_c_p)
        merged_ts_p.update(ts_p)
        merged_ts_c = dict(ts_c)
        merged_ts_c.update(ts_p_c)
        self._ts = _Stage(merged_ts_p, merged_ts_c)
        self.char_map = dict(merged_tw_c)
        self.char_map.update(merged_ts_c)
        self._glossary = None
        glossary_path = os.path.join(_OPENCC_DIR, "poe2_glossary.txt")
        if os.path.isfile(glossary_path):
            gp, gc = _load_dict("poe2_glossary.txt", reverse=False)
            if gp or gc:
                self._glossary = _Stage(gp, gc)
        self.use_glossary = False

    def convert(self, text):
        if not text:
            return text
        res = self._ts.convert(self._tw_rev.convert(text))
        if self.use_glossary and self._glossary is not None:
            res = self._glossary.convert(res)
        if _u16_len(res) != _u16_len(text):
            raise AssertionError("UTF-16LE length changed during T2S conversion")
        return res


_DEFAULT = None


def converter():
    global _DEFAULT
    if _DEFAULT is None:
        _DEFAULT = OpenCCT2S()
    return _DEFAULT


def set_glossary(enabled):
    converter().use_glossary = bool(enabled)


def to_simplified(text):
    return converter().convert(text)


def convert_dat_sc(data, is_datcl=False):
    """Convert Traditional Chinese strings in a PoE2 .datc64 (UTF-16LE) or .datcl64 (UTF-32LE)
    variable-length section to Simplified Chinese without corrupting binary uint64/uint32 fields.
    Returns (new_bytes, converted_char_count).
    """
    i = data.find(b"\xbb" * 8)
    if i < 0:
        return data, 0
    head, var = data[:i + 8], data[i + 8:]
    conv = converter()
    sc_cnt = 0

    if is_datcl:
        rem = len(var) % 4
        if rem:
            body, tail = var[:-rem], var[-rem:]
        else:
            body, tail = var, b""
        n4 = len(body) // 4
        if n4 == 0:
            return data, 0
        # Split into runs of non-zero UTF-32LE uint32 units; keep every single-unit run untouched
        # because uint64 offsets/IDs in .datcl64 appear as [lo_u32, 0] (length 1).
        arr = list(struct.unpack("<%dI" % n4, body))
        idx = 0
        changed = False
        while idx < n4:
            if arr[idx] == 0:
                idx += 1
                continue
            j = idx
            has_cjk = False
            valid_str = True
            while j < n4 and arr[j] != 0:
                cp = arr[j]
                if 0x3400 <= cp <= 0x9fff:
                    has_cjk = True
                elif not ((0x20 <= cp <= 0x10ffff or cp in (9, 10, 13)) and not (0xd800 <= cp <= 0xdfff)):
                    valid_str = False
                j += 1
            run_len = j - idx
            if run_len >= 2 and has_cjk and valid_str:
                if not (run_len == 2 and arr[idx + 1] < 0x20):
                    seg = "".join(chr(cp) for cp in arr[idx:j])
                    ns = conv.convert(seg)
                    if len(ns) != run_len:
                        raise AssertionError("UTF-32LE length changed during T2S conversion")
                    if ns != seg:
                        sc_cnt += sum(1 for a_, b_ in zip(seg, ns) if a_ != b_)
                        arr[idx:j] = [ord(c) for c in ns]
                        changed = True
            idx = j + 1
        if not changed:
            return data, 0
        nb = struct.pack("<%dI" % n4, *arr)
        assert len(nb) == len(body)
        return head + nb + tail, sc_cnt

    # .datc64: UTF-16LE strings mixed with 8-byte uint64 pointers/row-IDs.
    rem = len(var) % 2
    if rem:
        body, tail = var[:-rem], var[-rem:]
    else:
        body, tail = var, b""
    segs = body.decode("utf-16le", "surrogatepass").split("\x00")
    n_segs = len(segs)
    for k, seg in enumerate(segs):
        if not seg or not _CJK.search(seg):
            continue
        if not all((c >= " " or c in "\n\r\t") and not ("\ud800" <= c <= "\udfff") for c in seg):
            continue
        ea = 0
        j = k + 1
        while j < n_segs and segs[j] == "":
            ea += 1
            j += 1
        # In .datc64:
        # - A uint64 < 0x10000 is [lo16, 0, 0, 0] -> len(seg)==1 and ea>=2 (6+ trailing zero bytes).
        #   Real 1-char UTF-16LE strings are terminated by 4 zero bytes (ea==1); skip ea!=1.
        # - A uint64 in 0x00010000..0x00FFFFFF is [lo16, hi16, 0, 0] -> len(seg)==2, ord(seg[1])<0x100, ea>=1.
        if len(seg) == 1 and ea != 1:
            continue
        if len(seg) == 2 and ord(seg[1]) < 0x100 and ea >= 1:
            continue
        if len(seg) == 2 and ord(seg[1]) < 0x20:
            continue
        ns = conv.convert(seg)
        if _u16_len(ns) != _u16_len(seg):
            raise AssertionError("UTF-16LE length changed during T2S conversion")
        if ns != seg:
            sc_cnt += sum(1 for a_, b_ in zip(seg, ns) if a_ != b_)
            segs[k] = ns
    nb = "\x00".join(segs).encode("utf-16le", "surrogatepass")
    assert len(nb) == len(body)
    return head + nb + tail, sc_cnt


if __name__ == "__main__":
    samples = [
        "流亡黯道 2 · 繁體中文",
        "永凍弩箭、分裂彈藥、冰川瀑布",
        "點擊「一鍵漢化」後自動備份並驗證完整性",
        "裝備詞綴：+25% 暴擊率與移動速度",
        "發動技能後於乾坤之間產生護盾，什麼時候都能使用",
        "一目瞭然，這隻怪物已經死了，裏面有神聖石與崇高石",
        "<unique>{獵首} [CriticalStrike|暴擊] %1%",
    ]
    for s in samples:
        out = to_simplified(s)
        assert _u16_len(out) == _u16_len(s), (s, out)
        print(f"{s}\n  -> {out}")
