# Pure-Python OpenCC Traditional-to-Simplified converter (Apache-2.0 dictionaries in tools/opencc/).
# Guarantees exact UTF-16LE byte-length preservation so PoE2 .datc64/.datcl64 offsets stay valid.
import os
import re
import struct
from array import array

_OPENCC_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "opencc")
_CJK = re.compile(r"[\u3400-\u9fff]")
# Negative pre-filter for UTF-32LE CJK codepoints 0x00003400..0x00009fff (bytes XX 34..9f 00 00).
_CJK_U32_BYTES = re.compile(rb"[\x00-\xff][\x34-\x9f]\x00\x00")
_ZERO_U32 = b"\x00\x00\x00\x00"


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
        by_first = {}
        for k in phrases:
            by_first.setdefault(k[0], set()).add(len(k))
        self.lens_by_first = {ch: tuple(sorted(ls, reverse=True)) for ch, ls in by_first.items()}
        self.first_chars = frozenset(self.lens_by_first)
        self.trans = str.maketrans(chars) if chars else None

    def convert(self, s):
        fc = self.first_chars
        if not fc or fc.isdisjoint(s):
            return s.translate(self.trans) if self.trans else s
        out = []
        append = out.append
        i = 0
        n = len(s)
        ph = self.phrases
        ch_map = self.chars
        lbf = self.lens_by_first
        while i < n:
            c = s[i]
            lens = lbf.get(c)
            if lens is not None:
                rem = n - i
                hit = None
                for L in lens:
                    if L <= rem:
                        sub = s[i:i + L]
                        if sub in ph:
                            hit = ph[sub]
                            i += L
                            break
                if hit is not None:
                    append(hit)
                    continue
            append(ch_map.get(c, c))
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
        # All rules preserve exact UTF-16LE byte length; only re-encode when Python char count differs.
        if len(res) != len(text) and _u16_len(res) != _u16_len(text):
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
        if n4 == 0 or not _CJK_U32_BYTES.search(body):
            return data, 0
        # Split into runs of non-zero UTF-32LE uint32 units; keep every single-unit run untouched
        # because uint64 offsets/IDs in .datcl64 appear as [lo_u32, 0] (length 1).
        arr = array("I")
        arr.frombytes(body)
        idx = 0
        out_buf = None
        memo = {}
        while idx < n4:
            if arr[idx] == 0:
                idx += 1
                continue
            j = idx + 1
            while j < n4 and arr[j] != 0:
                j += 1
            run_len = j - idx
            if run_len >= 2 and not (run_len == 2 and arr[idx + 1] < 0x20):
                b0, b1 = idx * 4, j * 4
                raw_seg = body[b0:b1]
                # Fast byte check before decoding UTF-32LE
                if _CJK_U32_BYTES.search(raw_seg):
                    valid_str = True
                    has_cjk = False
                    for cp in arr[idx:j]:
                        if 0x3400 <= cp <= 0x9fff:
                            has_cjk = True
                        elif not ((0x20 <= cp <= 0x10ffff or cp in (9, 10, 13)) and not (0xd800 <= cp <= 0xdfff)):
                            valid_str = False
                            break
                    if has_cjk and valid_str:
                        ns = memo.get(raw_seg)
                        if ns is None:
                            seg = raw_seg.decode("utf-32le")
                            conv_s = conv.convert(seg)
                            if len(conv_s) != run_len:
                                raise AssertionError("UTF-32LE length changed during T2S conversion")
                            if conv_s != seg:
                                ns = (conv_s.encode("utf-32le"), sum(1 for a_, b_ in zip(seg, conv_s) if a_ != b_))
                            else:
                                ns = (raw_seg, 0)
                            memo[raw_seg] = ns
                        nb_seg, diff_n = ns
                        if diff_n:
                            if out_buf is None:
                                out_buf = bytearray(body)
                            out_buf[b0:b1] = nb_seg
                            sc_cnt += diff_n
            idx = j + 1
        if out_buf is None:
            return data, 0
        assert len(out_buf) == len(body)
        return head + bytes(out_buf) + tail, sc_cnt

    # .datc64: UTF-16LE strings mixed with 8-byte uint64 pointers/row-IDs.
    rem = len(var) % 2
    if rem:
        body, tail = var[:-rem], var[-rem:]
    else:
        body, tail = var, b""
    segs = body.decode("utf-16le", "surrogatepass").split("\x00")
    n_segs = len(segs)
    memo = {}
    cjk_search = _CJK.search
    conv_fn = conv.convert
    changed = False
    for k, seg in enumerate(segs):
        if not seg or not cjk_search(seg):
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
        hit = memo.get(seg)
        if hit is None:
            ns = conv_fn(seg)
            if len(ns) != len(seg) and _u16_len(ns) != _u16_len(seg):
                raise AssertionError("UTF-16LE length changed during T2S conversion")
            diff_n = sum(1 for a_, b_ in zip(seg, ns) if a_ != b_) if ns != seg else 0
            hit = (ns, diff_n)
            memo[seg] = hit
        ns, diff_n = hit
        if diff_n:
            sc_cnt += diff_n
            segs[k] = ns
            changed = True
    if not changed:
        return data, 0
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
