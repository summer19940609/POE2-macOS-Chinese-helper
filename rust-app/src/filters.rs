use crate::backend::{
    file_exists, format_system_time, game_mode, http_get_bytes, valid_game, STEAM_BACKUP_DIR,
};
use crate::config::{load_app_config, save_app_config, write_atomic, AppConfig, APP_VERSION};
use crate::poe_bundle::{decode_utf16le, decode_utf32le_z, BundleStore};
use chrono::{DateTime, Utc};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

pub const NS_TIERS: &[(&str, &str)] = &[
    ("0-SOFT", "0-SOFT（宽松 · 适合开荒）"),
    ("1-REGULAR", "1-REGULAR（常规 · 推荐）"),
    ("2-SEMI-STRICT", "2-SEMI-STRICT（半严格）"),
    ("3-STRICT", "3-STRICT（严格）"),
    ("4-VERY-STRICT", "4-VERY-STRICT（非常严格）"),
    ("5-UBER-STRICT", "5-UBER-STRICT（超严格）"),
    ("6-UBER-PLUS-STRICT", "6-UBER-PLUS-STRICT（极严）"),
];

const NS_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/NeverSinkDev/NeverSink-Filter-for-PoE2/releases/latest";
const NS_CACHE_TTL_SECS: i64 = 6 * 3600;

const BASE_TABLE: &str = "data/balance/baseitemtypes.datcl64";
const CLASS_TABLE: &str = "data/balance/itemclasses.datcl64";
const MOD_TABLE: &str = "data/balance/mods.datcl64";
const BASE_NAME_OFF: usize = 32;
const BASE_CLASS_FK_OFF: usize = 8;
const CLASS_NAME_OFF: usize = 8;
const MOD_NAME_OFF: usize = 98;
const CJK_MOD_WILDCARDS: &[&str] = &["的", "之"];

#[derive(Debug, Clone)]
pub struct FilterItem {
    pub name: String,
    pub size: u64,
    pub mod_time: String,
}

#[derive(Debug, Clone, Default)]
pub struct NeverSinkVersionInfo {
    pub local_tag: String,
    pub local_date: String,
    pub remote_tag: String,
    pub remote_date: String,
    pub has_update: bool,
}

#[derive(Debug, Clone, Default)]
struct FilterTranslateStats {
    lang: String,
    changed_lines: usize,
    unresolved: Vec<String>,
}

pub fn filters_dir(g: &Path) -> PathBuf {
    g.join("Preferences/ItemFilters")
}

fn localize_filter_filename(name: &str, lang: &str) -> String {
    let p = Path::new(name);
    let ext = p
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| format!(".{}", s))
        .unwrap_or_default();
    let stem = name.strip_suffix(&ext).unwrap_or(name);
    let stem = stem
        .strip_suffix(" [简中]")
        .or_else(|| stem.strip_suffix(" [繁中]"))
        .unwrap_or(stem);
    match lang {
        "sc" => format!("{} [简中]{}", stem, ext),
        "tw" => format!("{} [繁中]{}", stem, ext),
        _ => name.to_string(),
    }
}

fn split_dat(buf: &[u8]) -> Result<(usize, usize, &[u8], &[u8]), String> {
    if buf.len() < 12 {
        return Err("invalid datc64 buffer".into());
    }
    let rows = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    let pos = buf
        .windows(8)
        .position(|w| w == [0xBB; 8])
        .ok_or("datc64 boundary marker not found")?;
    if pos < 4 || rows == 0 {
        return Err("datc64 boundary marker invalid".into());
    }
    let fixed = &buf[4..pos];
    if fixed.len() % rows != 0 {
        return Err(format!(
            "datc64 fixed size {} not divisible by rows {}",
            fixed.len(),
            rows
        ));
    }
    let width = fixed.len() / rows;
    Ok((rows, width, fixed, &buf[pos..]))
}

fn read_dat_str(var: &[u8], ptr: u64, utf32: bool) -> Option<String> {
    let off = ptr as usize;
    if utf32 {
        if off < 8 || off + 4 > var.len() {
            return None;
        }
        let mut end = off;
        while end + 4 <= var.len() {
            if &var[end..end + 4] == b"\x00\x00\x00\x00" {
                return Some(decode_utf32le_z(&var[off..end]));
            }
            end += 4;
        }
        None
    } else {
        if off < 8 || off + 2 > var.len() {
            return None;
        }
        let mut end = off;
        while end + 2 <= var.len() {
            if &var[end..end + 2] == b"\x00\x00" {
                return Some(decode_utf16le(&var[off..end]));
            }
            end += 2;
        }
        None
    }
}

fn get_table(
    store: &mut BundleStore,
    idx: &[u8],
    path: &str,
) -> Result<Option<(Vec<u8>, bool)>, String> {
    if let Some(raw) = store.get_with_idx(idx, path)? {
        return Ok(Some((raw, path.to_ascii_lowercase().ends_with(".datcl64"))));
    }
    if path.to_ascii_lowercase().ends_with(".datcl64") {
        let alt = format!("{}64", &path[..path.len() - 1]);
        if let Some(raw) = store.get_with_idx(idx, &alt)? {
            return Ok(Some((raw, false)));
        }
    }
    Ok(None)
}

struct FilterTables {
    lang: String,
    cls_exact: HashMap<String, Vec<String>>,
    cls_rows: Vec<(usize, String, String)>,
    base_exact: HashMap<String, Vec<String>>,
    base_rows: Vec<(u64, String, String)>,
    mod_exact: HashMap<String, Vec<String>>,
}

fn unique_keep_order<I>(items: I) -> Vec<String>
where
    I: IntoIterator<Item = String>,
{
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for x in items {
        if !x.is_empty() && seen.insert(x.clone()) {
            out.push(x);
        }
    }
    out
}

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

fn load_tables(g: &Path) -> Result<FilterTables, String> {
    let mode = game_mode(g);
    let live_target = if mode == "standalone" {
        g.join("Content.ggpk")
    } else {
        g.to_path_buf()
    };
    let (mut st_live, idx_live) = BundleStore::open_with_index(&live_target, None)?;
    let (live_base_raw, live_base_u32) = get_table(&mut st_live, &idx_live, BASE_TABLE)?
        .ok_or_else(|| format!("missing {} in live game", BASE_TABLE))?;
    let (br, bw, bf, bv) = split_dat(&live_base_raw)?;

    for r in 0..br {
        let ptr = u64::from_le_bytes(
            bf[r * bw + BASE_NAME_OFF..r * bw + BASE_NAME_OFF + 8]
                .try_into()
                .unwrap(),
        );
        if read_dat_str(bv, ptr, live_base_u32).as_deref() == Some("Gold") {
            return Ok(FilterTables {
                lang: "en".to_string(),
                cls_exact: HashMap::new(),
                cls_rows: Vec::new(),
                base_exact: HashMap::new(),
                base_rows: Vec::new(),
                mod_exact: HashMap::new(),
            });
        }
    }

    let (mut st_en, idx_en) = if mode == "steam" {
        let ov = g.join(STEAM_BACKUP_DIR);
        if ov.is_dir() && file_exists(&ov.join("manifest.json")) {
            BundleStore::open_with_index(g, Some(&ov))?
        } else {
            BundleStore::open_with_index(g, None)?
        }
    } else {
        let bak = g.join("Content.ggpk.official");
        if file_exists(&bak) {
            BundleStore::open_with_index(&bak, None)?
        } else {
            BundleStore::open_with_index(&live_target, None)?
        }
    };

    let (en_base_raw, en_base_u32) =
        get_table(&mut st_en, &idx_en, BASE_TABLE)?.ok_or("missing EN baseitemtypes")?;
    let (en_cls_raw, en_cls_u32) =
        get_table(&mut st_en, &idx_en, CLASS_TABLE)?.ok_or("missing EN itemclasses")?;
    let (live_cls_raw, live_cls_u32) =
        get_table(&mut st_live, &idx_live, CLASS_TABLE)?.ok_or("missing live itemclasses")?;
    let (en_mod_raw, en_mod_u32) =
        get_table(&mut st_en, &idx_en, MOD_TABLE)?.ok_or("missing EN mods")?;
    let (live_mod_raw, live_mod_u32) =
        get_table(&mut st_live, &idx_live, MOD_TABLE)?.ok_or("missing live mods")?;

    let (ebr, ebw, ebf, ebv) = split_dat(&en_base_raw)?;
    let (ecr, ecw, ecf, ecv) = split_dat(&en_cls_raw)?;
    let (lcr, lcw, lcf, lcv) = split_dat(&live_cls_raw)?;
    let (emr, emw, emf, emv) = split_dat(&en_mod_raw)?;
    let (lmr, lmw, lmf, lmv) = split_dat(&live_mod_raw)?;

    if (ebr, ebw) != (br, bw) {
        return Err(format!(
            "baseitemtypes shape mismatch en=({},{}) live=({},{})",
            ebr, ebw, br, bw
        ));
    }
    if (ecr, ecw) != (lcr, lcw) {
        return Err(format!(
            "itemclasses shape mismatch en=({},{}) live=({},{})",
            ecr, ecw, lcr, lcw
        ));
    }
    if (emr, emw) != (lmr, lmw) {
        return Err(format!(
            "mods shape mismatch en=({},{}) live=({},{})",
            emr, emw, lmr, lmw
        ));
    }

    let mut cls_exact: HashMap<String, Vec<String>> = HashMap::new();
    let mut cls_rows = Vec::with_capacity(ecr);
    let mut found_quest = false;
    for r in 0..ecr {
        let ep = u64::from_le_bytes(
            ecf[r * ecw + CLASS_NAME_OFF..r * ecw + CLASS_NAME_OFF + 8]
                .try_into()
                .unwrap(),
        );
        let lp = u64::from_le_bytes(
            lcf[r * lcw + CLASS_NAME_OFF..r * lcw + CLASS_NAME_OFF + 8]
                .try_into()
                .unwrap(),
        );
        let es = read_dat_str(ecv, ep, en_cls_u32).unwrap_or_default();
        let ls = read_dat_str(lcv, lp, live_cls_u32).unwrap_or_default();
        if es == "Quest Items" {
            found_quest = true;
        }
        if !es.is_empty() && !ls.is_empty() {
            cls_exact
                .entry(es.to_ascii_lowercase())
                .or_default()
                .push(ls.clone());
            cls_rows.push((r, es, ls));
        }
    }
    if !found_quest {
        return Err("itemclasses sentinel 'Quest Items' not found at offset 8".into());
    }

    let mut base_exact: HashMap<String, Vec<String>> = HashMap::new();
    let mut base_rows = Vec::with_capacity(ebr);
    let mut found_gold = false;
    let mut gold_live = String::new();
    for r in 0..ebr {
        let ep = u64::from_le_bytes(
            ebf[r * ebw + BASE_NAME_OFF..r * ebw + BASE_NAME_OFF + 8]
                .try_into()
                .unwrap(),
        );
        let lp = u64::from_le_bytes(
            bf[r * bw + BASE_NAME_OFF..r * bw + BASE_NAME_OFF + 8]
                .try_into()
                .unwrap(),
        );
        let fk = u64::from_le_bytes(
            ebf[r * ebw + BASE_CLASS_FK_OFF..r * ebw + BASE_CLASS_FK_OFF + 8]
                .try_into()
                .unwrap(),
        );
        let es = read_dat_str(ebv, ep, en_base_u32).unwrap_or_default();
        let ls = read_dat_str(bv, lp, live_base_u32).unwrap_or_default();
        if es == "Gold" {
            found_gold = true;
            gold_live = ls.clone();
        }
        if !es.is_empty() && !ls.is_empty() {
            base_exact
                .entry(es.to_ascii_lowercase())
                .or_default()
                .push(ls.clone());
            base_rows.push((fk, es, ls));
        }
    }
    if !found_gold {
        return Err(
            "baseitemtypes sentinel 'Gold' not found at offset 32 (no English backup?)".into(),
        );
    }

    let mut mod_exact: HashMap<String, Vec<String>> = HashMap::new();
    let mut found_merc = false;
    for r in 0..emr {
        let ep = u64::from_le_bytes(
            emf[r * emw + MOD_NAME_OFF..r * emw + MOD_NAME_OFF + 8]
                .try_into()
                .unwrap(),
        );
        let lp = u64::from_le_bytes(
            lmf[r * lmw + MOD_NAME_OFF..r * lmw + MOD_NAME_OFF + 8]
                .try_into()
                .unwrap(),
        );
        let es = read_dat_str(emv, ep, en_mod_u32).unwrap_or_default();
        let ls = read_dat_str(lmv, lp, live_mod_u32).unwrap_or_default();
        if es == "Merciless" {
            found_merc = true;
        }
        if !es.is_empty() && !ls.is_empty() {
            mod_exact
                .entry(es.to_ascii_lowercase())
                .or_default()
                .push(ls);
        }
    }
    if !found_merc {
        return Err("mods sentinel 'Merciless' not found at offset 98".into());
    }

    for map in [&mut cls_exact, &mut base_exact, &mut mod_exact] {
        for v in map.values_mut() {
            *v = unique_keep_order(std::mem::take(v));
        }
    }

    let lang = if gold_live == "金币" {
        "sc"
    } else if gold_live == "金幣" {
        "tw"
    } else {
        "other"
    }
    .to_string();

    Ok(FilterTables {
        lang,
        cls_exact,
        cls_rows,
        base_exact,
        base_rows,
        mod_exact,
    })
}

fn split_lines_keep_ends(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            out.push(&text[start..=i]);
            start = i + 1;
        }
        i += 1;
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

fn parse_rule_line(line: &str) -> (&str, &str, String, Vec<String>, &str, &str, &str) {
    static RE_OP: OnceLock<Regex> = OnceLock::new();
    static RE_QUOTED: OnceLock<Regex> = OnceLock::new();
    let re_op =
        RE_OP.get_or_init(|| Regex::new(r"^((?:==|=|!=|<=|>=|<|>|!)(?:\s*\d+)?)\s*(.*)$").unwrap());
    let re_q = RE_QUOTED.get_or_init(|| Regex::new(r#""([^"]*)""#).unwrap());

    let (body, nl) = if let Some(b) = line.strip_suffix("\r\n") {
        (b, "\r\n")
    } else if let Some(b) = line.strip_suffix('\n') {
        (b, "\n")
    } else {
        (line, "")
    };

    let mut in_q = false;
    let mut comment_pos = None;
    for (i, ch) in body.char_indices() {
        if ch == '"' {
            in_q = !in_q;
        } else if ch == '#' && !in_q {
            comment_pos = Some(i);
            break;
        }
    }
    let (code, comment) = match comment_pos {
        Some(pos) => (&body[..pos], &body[pos..]),
        None => (body, ""),
    };
    let stripped = code.trim_start_matches([' ', '\t']);
    let indent = &code[..code.len() - stripped.len()];
    let core = stripped.trim_end_matches([' ', '\t']);
    let ws_tail = &stripped[core.len()..];
    if core.is_empty() {
        return (indent, "", String::new(), Vec::new(), comment, nl, ws_tail);
    }

    let mut split_iter = core.splitn(2, char::is_whitespace);
    let kw = split_iter.next().unwrap_or("");
    let rest_raw = split_iter.next().unwrap_or("").trim();
    let (op, rest) = if let Some(caps) = re_op.captures(rest_raw) {
        (
            caps[1].to_string(),
            caps.get(2).map(|m| m.as_str().trim()).unwrap_or(""),
        )
    } else {
        (String::new(), rest_raw)
    };
    let mut tokens: Vec<String> = re_q.captures_iter(rest).map(|c| c[1].to_string()).collect();
    if tokens.is_empty() && !rest.is_empty() {
        tokens = rest.split_whitespace().map(ToString::to_string).collect();
    }
    (indent, kw, op, tokens, comment, nl, ws_tail)
}

fn quote_list(items: &[String]) -> String {
    items
        .iter()
        .map(|x| format!("\"{}\"", x.replace('"', "")))
        .collect::<Vec<_>>()
        .join(" ")
}

fn resolve_class_ids(
    cls_rows: &[(usize, String, String)],
    op: &str,
    tokens: &[String],
) -> HashSet<u64> {
    let lows: Vec<String> = tokens.iter().map(|t| t.to_ascii_lowercase()).collect();
    let mut ids = HashSet::new();
    for (r, es, _) in cls_rows {
        let el = es.to_ascii_lowercase();
        let hit = if op == "==" {
            lows.iter().any(|l| l == &el)
        } else {
            lows.iter().any(|l| el.contains(l.as_str()))
        };
        if hit {
            ids.insert(*r as u64);
        }
    }
    ids
}

fn translate_filter_text(text: &str, tbl: &FilterTables) -> (String, FilterTranslateStats) {
    if tbl.lang == "en" {
        return (
            text.to_string(),
            FilterTranslateStats {
                lang: "en".to_string(),
                changed_lines: 0,
                unresolved: Vec::new(),
            },
        );
    }

    static RE_BLOCK: OnceLock<Regex> = OnceLock::new();
    let re_block = RE_BLOCK.get_or_init(|| Regex::new(r"^(?:Show|Hide|Minimal)\b").unwrap());

    let lines = split_lines_keep_ends(text);
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for line in lines {
        let s = line.trim_start_matches([' ', '\t']);
        if re_block.is_match(s) {
            if !cur.is_empty() {
                blocks.push(cur);
            }
            cur = vec![line];
        } else {
            cur.push(line);
        }
    }
    if !cur.is_empty() {
        blocks.push(cur);
    }

    let mut changed_lines = 0usize;
    let mut unresolved: Vec<String> = Vec::new();
    let mut out = String::with_capacity(text.len() + 4096);

    for blk in blocks {
        let mut block_cls_ids: Option<HashSet<u64>> = None;
        for &line in &blk {
            let (_, kw, op, tokens, _, _, _) = parse_rule_line(line);
            if kw == "Class" && !tokens.is_empty() {
                let cids = resolve_class_ids(&tbl.cls_rows, &op, &tokens);
                if !cids.is_empty() {
                    block_cls_ids = Some(match block_cls_ids {
                        None => cids,
                        Some(prev) => prev.intersection(&cids).copied().collect(),
                    });
                }
            }
        }

        for line in blk {
            let (indent, kw, op, tokens, comment, nl, ws_tail) = parse_rule_line(line);
            if !matches!(kw, "Class" | "BaseType" | "HasExplicitMod") || tokens.is_empty() {
                out.push_str(line);
                continue;
            }

            let mut new_op = op.clone();
            let mut new_tokens = Vec::new();
            let mut changed = false;

            match kw {
                "Class" => {
                    for tok in tokens {
                        if has_cjk(&tok) {
                            new_tokens.push(tok);
                            continue;
                        }
                        let tl = tok.to_ascii_lowercase();
                        let hits = if op == "==" {
                            tbl.cls_exact.get(&tl).cloned()
                        } else {
                            tbl.cls_exact.get(&tl).cloned().or_else(|| {
                                let v = unique_keep_order(
                                    tbl.cls_rows
                                        .iter()
                                        .filter(|(_, es, _)| es.to_ascii_lowercase().contains(&tl))
                                        .map(|(_, _, ls)| ls.clone()),
                                );
                                (!v.is_empty()).then_some(v)
                            })
                        };
                        if let Some(h) = hits {
                            new_tokens.extend(h);
                            changed = true;
                        } else {
                            unresolved.push(format!("Class:{}", tok));
                            new_tokens.push(tok);
                        }
                    }
                    new_tokens = unique_keep_order(new_tokens);
                }
                "BaseType" => {
                    let mut expanded_any = false;
                    for tok in tokens {
                        if has_cjk(&tok) {
                            new_tokens.push(tok);
                            continue;
                        }
                        let tl = tok.to_ascii_lowercase();
                        if op == "==" {
                            if let Some(hits) = tbl.base_exact.get(&tl) {
                                new_tokens.extend(hits.iter().cloned());
                                changed = true;
                            } else {
                                unresolved.push(format!("BaseType==:{}", tok));
                                new_tokens.push(tok);
                            }
                        } else {
                            let mut hits = unique_keep_order(
                                tbl.base_rows
                                    .iter()
                                    .filter(|(fk, es, _)| {
                                        block_cls_ids
                                            .as_ref()
                                            .map(|s| s.contains(fk))
                                            .unwrap_or(true)
                                            && es.to_ascii_lowercase().contains(&tl)
                                    })
                                    .map(|(_, _, ls)| ls.clone()),
                            );
                            if hits.is_empty() {
                                hits = unique_keep_order(
                                    tbl.base_rows
                                        .iter()
                                        .filter(|(_, es, _)| es.to_ascii_lowercase().contains(&tl))
                                        .map(|(_, _, ls)| ls.clone()),
                                );
                            }
                            if !hits.is_empty() {
                                new_tokens.extend(hits);
                                expanded_any = true;
                                changed = true;
                            } else {
                                unresolved.push(format!("BaseType:{}", tok));
                                new_tokens.push(tok);
                            }
                        }
                    }
                    new_tokens = unique_keep_order(new_tokens);
                    if expanded_any && op.is_empty() {
                        new_op = "==".to_string();
                    }
                }
                "HasExplicitMod" => {
                    let vowel_cnt = tokens
                        .iter()
                        .filter(|t| {
                            matches!(
                                t.to_ascii_lowercase().as_str(),
                                "a" | "e" | "i" | "o" | "u" | "y"
                            )
                        })
                        .count();
                    if tokens.len() >= 4 && vowel_cnt == tokens.len() {
                        new_tokens = CJK_MOD_WILDCARDS.iter().map(|s| (*s).to_string()).collect();
                        changed = true;
                    } else {
                        for tok in tokens {
                            if has_cjk(&tok) {
                                new_tokens.push(tok);
                                continue;
                            }
                            if let Some(hits) = tbl.mod_exact.get(&tok.to_ascii_lowercase()) {
                                new_tokens.extend(hits.iter().cloned());
                                changed = true;
                            } else {
                                unresolved.push(format!("HasExplicitMod:{}", tok));
                                new_tokens.push(tok);
                            }
                        }
                        new_tokens = unique_keep_order(new_tokens);
                    }
                }
                _ => {}
            }

            if changed {
                changed_lines += 1;
                let op_part = if new_op.is_empty() {
                    String::new()
                } else {
                    format!("{} ", new_op)
                };
                out.push_str(&format!(
                    "{}{} {}{}{}{}{}",
                    indent,
                    kw,
                    op_part,
                    quote_list(&new_tokens),
                    ws_tail,
                    comment,
                    nl
                ));
            } else {
                out.push_str(line);
            }
        }
    }

    (
        out,
        FilterTranslateStats {
            lang: tbl.lang.clone(),
            changed_lines,
            unresolved: unique_keep_order(unresolved),
        },
    )
}

fn translate_filter_file(g: &Path, src: &Path, dst: &Path) -> Result<FilterTranslateStats, String> {
    let raw = fs::read_to_string(src).map_err(|e| format!("读取过滤器失败：{}", e))?;
    let text = raw.strip_prefix('\u{FEFF}').unwrap_or(&raw);
    let tbl = load_tables(g).map_err(|e| format!("过滤器语言适配失败：{}", e))?;
    let (translated, stats) = translate_filter_text(text, &tbl);
    write_atomic(dst, translated.as_bytes()).map_err(|e| format!("写入过滤器失败：{}", e))?;
    Ok(stats)
}

fn format_translate_msg(prefix: &str, name: &str, st: &FilterTranslateStats) -> String {
    let mut msg = format!("{}{}", prefix, name);
    if st.lang == "sc" || st.lang == "tw" {
        let lang_name = if st.lang == "tw" { "繁中" } else { "简中" };
        msg.push_str(&format!(
            "（已自动适配{}，转换 {} 行",
            lang_name, st.changed_lines
        ));
        if !st.unresolved.is_empty() {
            msg.push_str(&format!("，{} 项未匹配", st.unresolved.len()));
        }
        msg.push('）');
    }
    msg.push_str("。进游戏 Esc → 选项 → 界面 → 物品过滤器 选择。");
    msg
}

pub fn list_filters(g: &Path) -> Result<Vec<FilterItem>, String> {
    if !valid_game(g) {
        return Ok(Vec::new());
    }
    let dir = filters_dir(g);
    let ents = match fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut out = Vec::new();
    for entry in ents.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("._") || !name.to_ascii_lowercase().ends_with(".filter") {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let mod_time = meta
            .modified()
            .ok()
            .map(format_system_time)
            .unwrap_or_default();
        out.push(FilterItem {
            name,
            size: meta.len(),
            mod_time,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

pub fn open_filters_dir(g: &Path) -> Result<(), String> {
    if !valid_game(g) {
        return Err("还没有找到游戏目录".to_string());
    }
    let dir = filters_dir(g);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Command::new("/usr/bin/open")
        .arg(&dir)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn import_filter_from_path(g: &Path, src: &Path) -> Result<String, String> {
    if !valid_game(g) {
        return Err("还没有找到游戏目录".to_string());
    }
    let name = src
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("无效的过滤器文件名")?;
    if !name.to_ascii_lowercase().ends_with(".filter") {
        return Err("请选择后缀为 .filter 的文件".to_string());
    }
    let meta = fs::metadata(src).map_err(|e| e.to_string())?;
    if meta.len() == 0 || meta.len() > (5 << 20) {
        return Err("过滤器文件为空或超过 5 MB".to_string());
    }
    let dir = filters_dir(g);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let tmp_out = dir.join(format!("{}.poe2zh.tmp", name));
    let tr = translate_filter_file(g, src, &tmp_out).inspect_err(|_| {
        let _ = fs::remove_file(&tmp_out);
    })?;
    let final_name = localize_filter_filename(name, &tr.lang);
    let dst = dir.join(&final_name);
    fs::rename(&tmp_out, &dst).map_err(|e| {
        let _ = fs::remove_file(&tmp_out);
        e.to_string()
    })?;
    Ok(format_translate_msg("✅ 已导入过滤器：", &final_name, &tr))
}

pub fn translate_filter(g: &Path, name: &str) -> Result<String, String> {
    if !valid_game(g) {
        return Err("还没有找到游戏目录".to_string());
    }
    if name.is_empty()
        || Path::new(name).file_name().and_then(|s| s.to_str()) != Some(name)
        || !name.to_ascii_lowercase().ends_with(".filter")
    {
        return Err("无效的过滤器文件名".to_string());
    }
    let dir = filters_dir(g);
    let src = dir.join(name);
    if !file_exists(&src) {
        return Err(format!("找不到过滤器文件：{}", name));
    }
    let tmp_out = dir.join(format!("{}.poe2zh.tmp", name));
    let tr = translate_filter_file(g, &src, &tmp_out).inspect_err(|_| {
        let _ = fs::remove_file(&tmp_out);
    })?;
    if tr.lang == "en" {
        let _ = fs::remove_file(&tmp_out);
        return Ok("当前游戏为英文原版，无需转中文。".to_string());
    }
    let final_name = localize_filter_filename(name, &tr.lang);
    fs::rename(&tmp_out, dir.join(&final_name)).map_err(|e| {
        let _ = fs::remove_file(&tmp_out);
        e.to_string()
    })?;
    Ok(format_translate_msg(
        "✅ 已生成适配过滤器：",
        &final_name,
        &tr,
    ))
}

pub fn delete_filter(g: &Path, name: &str) -> Result<(), String> {
    if !valid_game(g) {
        return Err("还没有找到游戏目录".to_string());
    }
    if name.is_empty()
        || Path::new(name).file_name().and_then(|s| s.to_str()) != Some(name)
        || !name.to_ascii_lowercase().ends_with(".filter")
    {
        return Err("无效的过滤器文件名".to_string());
    }
    fs::remove_file(filters_dir(g).join(name)).map_err(|e| e.to_string())
}

fn fetch_ns_latest_release() -> Result<(String, String), String> {
    let ua = format!("poe2zh-helper/{}", APP_VERSION);
    let (code, body) = http_get_bytes(
        NS_LATEST_RELEASE_URL,
        &[
            ("User-Agent", &ua),
            ("Accept", "application/vnd.github+json"),
        ],
        8,
    )?;
    if code != 200 {
        return Err(format!("HTTP {}", code));
    }
    let v: serde_json::Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    let tag = v
        .get("tag_name")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if tag.is_empty() {
        return Err("release 无 tag_name".to_string());
    }
    let date = v
        .get("published_at")
        .and_then(|x| x.as_str())
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_default();
    Ok((tag, date))
}

fn refresh_ns_remote(mut cfg: AppConfig, force: bool) -> AppConfig {
    if !force && !cfg.ns_remote_tag.is_empty() {
        if let Ok(dt) = DateTime::parse_from_rfc3339(&cfg.ns_remote_checked) {
            if (Utc::now() - dt.with_timezone(&Utc)).num_seconds() < NS_CACHE_TTL_SECS {
                return cfg;
            }
        }
    }
    if let Ok((tag, date)) = fetch_ns_latest_release() {
        cfg.ns_remote_tag = tag;
        cfg.ns_remote_date = date;
        cfg.ns_remote_checked = Utc::now().to_rfc3339();
        let _ = save_app_config(&cfg);
    }
    cfg
}

pub fn neversink_version() -> NeverSinkVersionInfo {
    let cfg = refresh_ns_remote(load_app_config(), false);
    ns_version_info(&cfg)
}

pub fn ns_version_info(cfg: &AppConfig) -> NeverSinkVersionInfo {
    NeverSinkVersionInfo {
        local_tag: cfg.ns_filter_tag.clone(),
        local_date: cfg.ns_filter_date.clone(),
        remote_tag: cfg.ns_remote_tag.clone(),
        remote_date: cfg.ns_remote_date.clone(),
        has_update: !cfg.ns_filter_tag.is_empty()
            && !cfg.ns_remote_tag.is_empty()
            && cfg.ns_filter_tag != cfg.ns_remote_tag,
    }
}

pub fn download_neversink(g: &Path, tier: &str) -> Result<String, String> {
    if !valid_game(g) {
        return Err("还没有找到游戏目录".to_string());
    }
    let tier = tier.trim();
    if !NS_TIERS.iter().any(|(k, _)| *k == tier) {
        return Err(format!("不支持的 NeverSink 档位：{}", tier));
    }
    let filename = format!("NeverSink's filter 2 - {}.filter", tier);
    let encoded = filename.replace(' ', "%20").replace('\'', "%27");
    let raw_url = format!(
        "https://raw.githubusercontent.com/NeverSinkDev/NeverSink-Filter-for-PoE2/main/{}",
        encoded
    );
    let ua = format!("poe2zh-helper/{}", APP_VERSION);
    let (code, data) = http_get_bytes(&raw_url, &[("User-Agent", &ua)], 20)
        .map_err(|e| format!("下载失败（检查网络/代理）：{}", e))?;
    if code != 200 {
        return Err(format!("下载失败（HTTP {}）", code));
    }
    if data.is_empty() || data.len() > (5 << 20) {
        return Err("下载内容异常（空文件或超过 5 MB）".to_string());
    }
    let txt = String::from_utf8_lossy(&data);
    if !txt.contains("Show") && !txt.contains("Hide") {
        return Err("下载内容不是有效的 PoE 2 过滤器".to_string());
    }
    let dir = filters_dir(g);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let raw_tmp = dir.join(format!("{}.raw.poe2zh.tmp", filename));
    let out_tmp = dir.join(format!("{}.poe2zh.tmp", filename));
    fs::write(&raw_tmp, &data).map_err(|e| e.to_string())?;
    let tr = translate_filter_file(g, &raw_tmp, &out_tmp).inspect_err(|_| {
        let _ = fs::remove_file(&raw_tmp);
        let _ = fs::remove_file(&out_tmp);
    })?;
    let _ = fs::remove_file(&raw_tmp);
    let final_name = localize_filter_filename(&filename, &tr.lang);
    fs::rename(&out_tmp, dir.join(&final_name)).map_err(|e| {
        let _ = fs::remove_file(&out_tmp);
        e.to_string()
    })?;

    let mut cfg = refresh_ns_remote(load_app_config(), true);
    let ver_note = if !cfg.ns_remote_tag.is_empty() {
        cfg.ns_filter_tag = cfg.ns_remote_tag.clone();
        cfg.ns_filter_date = cfg.ns_remote_date.clone();
        cfg.ns_filter_tier = tier.to_string();
        let _ = save_app_config(&cfg);
        format!("（NeverSink {}）", cfg.ns_remote_tag)
    } else {
        String::new()
    };
    Ok(format_translate_msg(
        &format!(
            "✅ 已下载并安装{}（{:.0} KB）：",
            ver_note,
            data.len() as f64 / 1024.0
        ),
        &final_name,
        &tr,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localize_filename_replaces_existing_suffix() {
        assert_eq!(
            localize_filter_filename("NeverSink's filter 2 - 1-REGULAR.filter", "sc"),
            "NeverSink's filter 2 - 1-REGULAR [简中].filter"
        );
        assert_eq!(
            localize_filter_filename("test [简中].filter", "tw"),
            "test [繁中].filter"
        );
        assert_eq!(localize_filter_filename("test.filter", "en"), "test.filter");
    }

    #[test]
    fn translate_filter_text_handles_class_basetype_and_vowel_trick() {
        let tbl = FilterTables {
            lang: "sc".to_string(),
            cls_exact: HashMap::from([("rings".to_string(), vec!["戒指".to_string()])]),
            cls_rows: vec![(5, "Rings".to_string(), "戒指".to_string())],
            base_exact: HashMap::from([("gold".to_string(), vec!["金币".to_string()])]),
            base_rows: vec![
                (5, "Ruby Ring".to_string(), "红玉戒指".to_string()),
                (9, "Gold".to_string(), "金币".to_string()),
            ],
            mod_exact: HashMap::from([("merciless".to_string(), vec!["无情".to_string()])]),
        };
        let src = "Show\n\tClass == \"Rings\"\n\tBaseType \"Ruby\"\n\tHasExplicitMod >=4 \"a\" \"e\" \"i\" \"o\"\n";
        let (out, stats) = translate_filter_text(src, &tbl);
        assert_eq!(stats.changed_lines, 3);
        assert!(out.contains("Class == \"戒指\""));
        assert!(out.contains("BaseType == \"红玉戒指\""));
        assert!(out.contains("HasExplicitMod >=4 \"的\" \"之\""));
    }
}
