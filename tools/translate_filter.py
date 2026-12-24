#!/usr/bin/env python3
"""Translate English PoE 2 .filter files to match the active game language tables.

When poe2zh patches data/balance/*.datc64 with Traditional or Simplified Chinese
tables, the PoE 2 client validates BaseType, Class, and HasExplicitMod in
.filter files against the localized strings inside those active tables.

Usage:
  python3 translate_filter.py <game_dir> <input.filter> <output.filter>
"""
import json
import os
import re
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import poeget

BASE_TABLE = "data/balance/baseitemtypes.datcl64"
CLASS_TABLE = "data/balance/itemclasses.datcl64"
MOD_TABLE = "data/balance/mods.datcl64"

BASE_NAME_OFF = 32
BASE_CLASS_FK_OFF = 8
CLASS_NAME_OFF = 8
MOD_NAME_OFF = 98

VOWELS = {"a", "e", "i", "o", "u", "y"}
# Fallback single-character markers for NeverSink's vowel trick (HasExplicitMod >=5 "a" "o" "e" "u" "i" "y")
# which matches Chinese prefix ("...的") / suffix ("...之") names.
CJK_MOD_WILDCARDS = ["的", "之"]

RE_OP_REST = re.compile(r"^((?:==|=|!=|<=|>=|<|>|!)(?:\s*\d+)?)\s*(.*)$")
RE_QUOTED = re.compile(r'"([^"]*)"')
RE_BLOCK_HEAD = re.compile(r"^(Show|Hide|Minimal)\b")


def split_dat(buf):
    if not buf or len(buf) < 12:
        raise ValueError("invalid datc64 buffer")
    rows = struct.unpack_from("<I", buf, 0)[0]
    pos = buf.find(b"\xbb" * 8)
    if pos < 4 or rows == 0:
        raise ValueError("datc64 boundary marker not found")
    fixed = buf[4:pos]
    if len(fixed) % rows != 0:
        raise ValueError(f"datc64 fixed size {len(fixed)} not divisible by rows {rows}")
    width = len(fixed) // rows
    return rows, width, fixed, buf[pos:]


def read_str(var, off, utf32=True):
    if utf32:
        if off < 8 or off >= len(var) - 4:
            return None
        end = var.find(b"\x00\x00\x00\x00", off)
        while end != -1 and (end - off) % 4 != 0:
            end = var.find(b"\x00\x00\x00\x00", end + 1)
        if end == -1:
            return None
        return var[off:end].decode("utf-32le", errors="replace")
    if off < 8 or off >= len(var) - 2:
        return None
    end = var.find(b"\x00\x00", off)
    while end != -1 and (end - off) % 2 != 0:
        end = var.find(b"\x00\x00", end + 1)
    if end == -1:
        return None
    return var[off:end].decode("utf-16le", errors="replace")


def get_table(store, path):
    raw = store.get(path)
    if raw is not None:
        return raw, path.lower().endswith(".datcl64")
    alt = path[:-1] + "64" if path.lower().endswith(".datcl64") else path
    if alt != path:
        raw = store.get(alt)
        if raw is not None:
            return raw, False
    return None, path.lower().endswith(".datcl64")


def has_cjk(s):
    return any("\u4e00" <= ch <= "\u9fff" for ch in s)


def unique_keep_order(items):
    seen = set()
    out = []
    for x in items:
        if x and x not in seen:
            seen.add(x)
            out.append(x)
    return out


def quote_list(items):
    return " ".join('"' + x.replace('"', "") + '"' for x in items)


def parse_rule_line(line):
    """Split a filter rule line into (indent, kw, op, tokens, trailing_comment, nl)."""
    nl = ""
    if line.endswith("\r\n"):
        nl = "\r\n"
        body = line[:-2]
    elif line.endswith("\n"):
        nl = "\n"
        body = line[:-1]
    else:
        body = line

    # Split trailing comment outside double quotes
    in_q = False
    comment_pos = -1
    for i, ch in enumerate(body):
        if ch == '"':
            in_q = not in_q
        elif ch == "#" and not in_q:
            comment_pos = i
            break
    if comment_pos >= 0:
        code, comment = body[:comment_pos], body[comment_pos:]
    else:
        code, comment = body, ""

    stripped = code.lstrip(" \t")
    indent = code[: len(code) - len(stripped)]
    core = stripped.rstrip(" \t")
    ws_tail = stripped[len(core) :]
    if not core:
        return indent, "", "", [], comment, nl, ws_tail

    parts = core.split(None, 1)
    kw = parts[0]
    rest = parts[1].strip() if len(parts) > 1 else ""
    op = ""
    m = RE_OP_REST.match(rest)
    if m:
        op, rest = m.group(1), m.group(2).strip()
    tokens = RE_QUOTED.findall(rest)
    if not tokens and rest:
        tokens = rest.split()
    return indent, kw, op, tokens, comment, nl, ws_tail


def open_en_store(game_dir):
    ov = os.path.join(game_dir, ".poe2zh-official")
    if os.path.isdir(ov) and os.path.isfile(os.path.join(ov, "manifest.json")):
        return poeget.Store(game_dir, overlay=ov)
    ggpk_bak = os.path.join(game_dir, "PathOfExileClient.app/Contents/Resources/Content.ggpk.official")
    if os.path.isfile(ggpk_bak):
        return poeget.Store(ggpk_bak)
    return poeget.Store(game_dir)


def load_tables(game_dir):
    st_live = poeget.Store(game_dir)
    live_base_raw, live_base_u32 = get_table(st_live, BASE_TABLE)
    if live_base_raw is None:
        raise RuntimeError(f"missing {BASE_TABLE} in live game")
    br, bw, bf, bv = split_dat(live_base_raw)

    # Check if active table is already English
    gold_is_en = False
    for r in range(br):
        s = read_str(bv, struct.unpack_from("<Q", bf, r * bw + BASE_NAME_OFF)[0], live_base_u32)
        if s == "Gold":
            gold_is_en = True
            break
    if gold_is_en:
        return {"lang": "en"}

    st_en = open_en_store(game_dir)
    en_base_raw, en_base_u32 = get_table(st_en, BASE_TABLE)
    en_cls_raw, en_cls_u32 = get_table(st_en, CLASS_TABLE)
    live_cls_raw, live_cls_u32 = get_table(st_live, CLASS_TABLE)
    en_mod_raw, en_mod_u32 = get_table(st_en, MOD_TABLE)
    live_mod_raw, live_mod_u32 = get_table(st_live, MOD_TABLE)
    for name, raw in [
        ("EN baseitemtypes", en_base_raw),
        ("EN itemclasses", en_cls_raw),
        ("live itemclasses", live_cls_raw),
        ("EN mods", en_mod_raw),
        ("live mods", live_mod_raw),
    ]:
        if raw is None:
            raise RuntimeError(f"missing {name}")

    ebr, ebw, ebf, ebv = split_dat(en_base_raw)
    ecr, ecw, ecf, ecv = split_dat(en_cls_raw)
    lcr, lcw, lcf, lcv = split_dat(live_cls_raw)
    emr, emw, emf, emv = split_dat(en_mod_raw)
    lmr, lmw, lmf, lmv = split_dat(live_mod_raw)

    if (ebr, ebw) != (br, bw):
        raise RuntimeError(f"baseitemtypes shape mismatch en=({ebr},{ebw}) live=({br},{bw})")
    if (ecr, ecw) != (lcr, lcw):
        raise RuntimeError(f"itemclasses shape mismatch en=({ecr},{ecw}) live=({lcr},{lcw})")
    if (emr, emw) != (lmr, lmw):
        raise RuntimeError(f"mods shape mismatch en=({emr},{emw}) live=({lmr},{lmw})")

    # Verify column offsets using known sentinel strings
    cls_exact = {}
    cls_rows = []
    found_quest = False
    for r in range(ecr):
        es = read_str(ecv, struct.unpack_from("<Q", ecf, r * ecw + CLASS_NAME_OFF)[0], en_cls_u32)
        ls = read_str(lcv, struct.unpack_from("<Q", lcf, r * lcw + CLASS_NAME_OFF)[0], live_cls_u32)
        if es == "Quest Items":
            found_quest = True
        if es and ls:
            cls_exact.setdefault(es.lower(), []).append(ls)
            cls_rows.append((r, es, ls))
    if not found_quest:
        raise RuntimeError("itemclasses sentinel 'Quest Items' not found at offset 8")

    base_exact = {}
    base_rows = []
    found_gold = False
    gold_live = ""
    for r in range(ebr):
        es = read_str(ebv, struct.unpack_from("<Q", ebf, r * ebw + BASE_NAME_OFF)[0], en_base_u32)
        ls = read_str(bv, struct.unpack_from("<Q", bf, r * bw + BASE_NAME_OFF)[0], live_base_u32)
        fk = struct.unpack_from("<Q", ebf, r * ebw + BASE_CLASS_FK_OFF)[0]
        if es == "Gold":
            found_gold = True
            gold_live = ls or ""
        if es and ls:
            base_exact.setdefault(es.lower(), []).append(ls)
            base_rows.append((fk, es, ls))
    if not found_gold:
        raise RuntimeError("baseitemtypes sentinel 'Gold' not found at offset 32 (no English backup?)")

    mod_exact = {}
    found_merc = False
    for r in range(emr):
        es = read_str(emv, struct.unpack_from("<Q", emf, r * emw + MOD_NAME_OFF)[0], en_mod_u32)
        ls = read_str(lmv, struct.unpack_from("<Q", lmf, r * lmw + MOD_NAME_OFF)[0], live_mod_u32)
        if es == "Merciless":
            found_merc = True
        if es and ls:
            mod_exact.setdefault(es.lower(), []).append(ls)
    if not found_merc:
        raise RuntimeError("mods sentinel 'Merciless' not found at offset 98")

    for d in (cls_exact, base_exact, mod_exact):
        for k in list(d.keys()):
            d[k] = unique_keep_order(d[k])

    lang = "sc" if gold_live == "金币" else ("tw" if gold_live == "金幣" else "other")
    return {
        "lang": lang,
        "cls_exact": cls_exact,
        "cls_rows": cls_rows,
        "base_exact": base_exact,
        "base_rows": base_rows,
        "mod_exact": mod_exact,
    }


def resolve_class_ids(cls_rows, op, tokens):
    ids = set()
    lows = [t.lower() for t in tokens]
    for r, es, _ls in cls_rows:
        el = es.lower()
        if op == "==":
            if el in lows:
                ids.add(r)
        else:
            if any(t in el for t in lows):
                ids.add(r)
    return ids


def translate_filter_text(text, tbl):
    if tbl["lang"] == "en":
        return text, {"lang": "en", "changed_lines": 0, "unresolved": []}

    lines = text.splitlines(keepends=True)
    # Split into rule blocks (header + body) so BaseType substring expansions can use block Class constraints
    blocks = []
    cur = []
    for line in lines:
        s = line.lstrip(" \t")
        if RE_BLOCK_HEAD.match(s):
            if cur:
                blocks.append(cur)
            cur = [line]
        else:
            cur.append(line)
    if cur:
        blocks.append(cur)

    stats = {
        "lang": tbl["lang"],
        "changed_lines": 0,
        "class_lines": 0,
        "basetype_lines": 0,
        "mod_lines": 0,
        "expanded_tokens": 0,
        "unresolved": [],
    }
    out_lines = []
    cls_exact = tbl["cls_exact"]
    cls_rows = tbl["cls_rows"]
    base_exact = tbl["base_exact"]
    base_rows = tbl["base_rows"]
    mod_exact = tbl["mod_exact"]

    for blk in blocks:
        # First pass: determine any Class row ID constraints inside this block
        block_cls_ids = None
        for line in blk:
            _, kw, op, tokens, _, _, _ = parse_rule_line(line)
            if kw == "Class" and tokens:
                cids = resolve_class_ids(cls_rows, op, tokens)
                if cids:
                    block_cls_ids = cids if block_cls_ids is None else (block_cls_ids & cids)

        for line in blk:
            indent, kw, op, tokens, comment, nl, ws_tail = parse_rule_line(line)
            if kw not in ("Class", "BaseType", "HasExplicitMod") or not tokens:
                out_lines.append(line)
                continue

            new_op = op
            new_tokens = []
            changed = False

            if kw == "Class":
                for tok in tokens:
                    if has_cjk(tok):
                        new_tokens.append(tok)
                        continue
                    tl = tok.lower()
                    if op == "==":
                        hits = cls_exact.get(tl)
                    else:
                        hits = cls_exact.get(tl) or unique_keep_order(
                            ls for _, es, ls in cls_rows if tl in es.lower()
                        )
                    if hits:
                        new_tokens.extend(hits)
                        changed = True
                    else:
                        new_tokens.append(tok)
                        stats["unresolved"].append(f"Class:{tok}")
                new_tokens = unique_keep_order(new_tokens)
                if changed:
                    stats["class_lines"] += 1

            elif kw == "BaseType":
                expanded_any = False
                for tok in tokens:
                    if has_cjk(tok):
                        new_tokens.append(tok)
                        continue
                    tl = tok.lower()
                    if op == "==":
                        hits = base_exact.get(tl)
                        if hits:
                            new_tokens.extend(hits)
                            changed = True
                        else:
                            new_tokens.append(tok)
                            stats["unresolved"].append(f"BaseType==:{tok}")
                    else:
                        # Substring match: prefer exact match if token matches full name(s) and is not a broad prefix
                        hits = unique_keep_order(
                            ls
                            for fk, es, ls in base_rows
                            if (block_cls_ids is None or fk in block_cls_ids) and tl in es.lower()
                        )
                        if not hits:
                            # Fallback without class filter in case item changed class
                            hits = unique_keep_order(
                                ls for _, es, ls in base_rows if tl in es.lower()
                            )
                        if hits:
                            new_tokens.extend(hits)
                            expanded_any = True
                            changed = True
                            stats["expanded_tokens"] += 1
                        else:
                            new_tokens.append(tok)
                            stats["unresolved"].append(f"BaseType:{tok}")
                new_tokens = unique_keep_order(new_tokens)
                if expanded_any and not op:
                    new_op = "=="
                if changed:
                    stats["basetype_lines"] += 1

            elif kw == "HasExplicitMod":
                vowel_cnt = sum(1 for t in tokens if t.lower() in VOWELS)
                if len(tokens) >= 4 and vowel_cnt == len(tokens):
                    new_tokens = list(CJK_MOD_WILDCARDS)
                    changed = True
                else:
                    for tok in tokens:
                        if has_cjk(tok):
                            new_tokens.append(tok)
                            continue
                        hits = mod_exact.get(tok.lower())
                        if hits:
                            new_tokens.extend(hits)
                            changed = True
                        else:
                            new_tokens.append(tok)
                            stats["unresolved"].append(f"HasExplicitMod:{tok}")
                    new_tokens = unique_keep_order(new_tokens)
                if changed:
                    stats["mod_lines"] += 1

            if changed:
                stats["changed_lines"] += 1
                op_part = (new_op + " ") if new_op else ""
                rebuilt = f"{indent}{kw} {op_part}{quote_list(new_tokens)}{ws_tail}{comment}{nl}"
                out_lines.append(rebuilt)
            else:
                out_lines.append(line)

    stats["unresolved"] = unique_keep_order(stats["unresolved"])
    return "".join(out_lines), stats


def main():
    if len(sys.argv) != 4:
        sys.exit("usage: translate_filter.py <game_dir> <input.filter> <output.filter>")
    game_dir, in_path, out_path = sys.argv[1], sys.argv[2], sys.argv[3]
    with open(in_path, "r", encoding="utf-8-sig") as f:
        text = f.read()
    tbl = load_tables(game_dir)
    translated, stats = translate_filter_text(text, tbl)
    tmp = out_path + ".poe2zh.tmp"
    with open(tmp, "w", encoding="utf-8", newline="") as f:
        f.write(translated)
    os.replace(tmp, out_path)
    print(json.dumps(stats, ensure_ascii=False))


if __name__ == "__main__":
    main()
