use std::collections::{BTreeSet, HashMap};

const TW_VARIANTS_REV_PHRASES: &str = include_str!("../../tools/opencc/TWVariantsRevPhrases.txt");
const TW_VARIANTS: &str = include_str!("../../tools/opencc/TWVariants.txt");
const TS_PHRASES: &str = include_str!("../../tools/opencc/TSPhrases.txt");
const TS_CHARACTERS: &str = include_str!("../../tools/opencc/TSCharacters.txt");
const POE2_GLOSSARY: &str = include_str!("../../tools/opencc/poe2_glossary.txt");

#[inline]
pub fn u16_len(s: &str) -> usize {
    s.encode_utf16().count() * 2
}

#[derive(Debug, Clone)]
struct DictStage {
    phrases: HashMap<String, String>,
    chars: HashMap<char, String>,
    /// Descending phrase lengths in chars per first char
    lens_by_first: HashMap<char, Vec<usize>>,
}

impl DictStage {
    fn new(phrases: HashMap<String, String>, chars: HashMap<char, String>) -> Self {
        let mut by_first: HashMap<char, BTreeSet<usize>> = HashMap::new();
        for k in phrases.keys() {
            if let Some(ch) = k.chars().next() {
                by_first.entry(ch).or_default().insert(k.chars().count());
            }
        }
        let mut lens_by_first = HashMap::with_capacity(by_first.len());
        for (ch, set) in by_first {
            let desc: Vec<usize> = set.into_iter().rev().collect();
            lens_by_first.insert(ch, desc);
        }
        Self {
            phrases,
            chars,
            lens_by_first,
        }
    }

    fn convert(&self, s: &str) -> String {
        if s.is_empty() {
            return String::new();
        }
        let has_phrase_start = s.chars().any(|c| self.lens_by_first.contains_key(&c));
        if !has_phrase_start {
            let mut out = String::with_capacity(s.len());
            for c in s.chars() {
                if let Some(rep) = self.chars.get(&c) {
                    out.push_str(rep);
                } else {
                    out.push(c);
                }
            }
            return out;
        }

        let chars: Vec<char> = s.chars().collect();
        let n = chars.len();
        let mut out = String::with_capacity(s.len());
        let mut i = 0usize;
        while i < n {
            let c = chars[i];
            let mut matched = false;
            if let Some(lens) = self.lens_by_first.get(&c) {
                let rem = n - i;
                for &len in lens {
                    if len <= rem {
                        let sub: String = chars[i..i + len].iter().collect();
                        if let Some(rep) = self.phrases.get(&sub) {
                            out.push_str(rep);
                            i += len;
                            matched = true;
                            break;
                        }
                    }
                }
            }
            if !matched {
                if let Some(rep) = self.chars.get(&c) {
                    out.push_str(rep);
                } else {
                    out.push(c);
                }
                i += 1;
            }
        }
        out
    }
}

fn load_dict(text: &str, reverse: bool) -> (HashMap<String, String>, HashMap<char, String>) {
    let mut phrases: HashMap<String, String> = HashMap::new();
    let mut chars: HashMap<char, String> = HashMap::new();
    let mut prefer: HashMap<String, String> = HashMap::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('#') {
            if reverse {
                if let Some((_, rest)) = line.split_once("@reverse-prefer:") {
                    let toks: Vec<&str> = rest.split_whitespace().collect();
                    if toks.len() >= 2 {
                        prefer.insert(toks[0].to_string(), toks[1].to_string());
                    }
                }
            }
            continue;
        }
        let Some((k, v_part)) = line.split_once('\t') else {
            continue;
        };
        let vs: Vec<&str> = v_part.split_whitespace().collect();
        if vs.is_empty() {
            continue;
        }
        if reverse {
            for v in vs {
                if u16_len(v) != u16_len(k) {
                    continue;
                }
                if v.chars().count() > 1 {
                    if let Some(pref) = prefer.get(v) {
                        phrases.insert(v.to_string(), pref.clone());
                    } else {
                        phrases
                            .entry(v.to_string())
                            .or_insert_with(|| k.to_string());
                    }
                } else if let Some(vc) = v.chars().next() {
                    if let Some(pref) = prefer.get(v) {
                        chars.insert(vc, pref.clone());
                    } else {
                        chars.entry(vc).or_insert_with(|| k.to_string());
                    }
                }
            }
        } else {
            let v = vs[0];
            if u16_len(k) != u16_len(v) {
                continue;
            }
            if k.chars().count() > 1 {
                phrases.insert(k.to_string(), v.to_string());
            } else if let Some(kc) = k.chars().next() {
                chars.insert(kc, v.to_string());
            }
        }
    }
    (phrases, chars)
}

#[derive(Debug, Clone)]
pub struct OpenCcT2S {
    tw_rev: DictStage,
    ts: DictStage,
    glossary: DictStage,
    pub use_glossary: bool,
}

impl OpenCcT2S {
    pub fn new(use_glossary: bool) -> Self {
        let (tw_vp, tw_vc) = load_dict(TW_VARIANTS, true);
        let (tw_rp, tw_rc) = load_dict(TW_VARIANTS_REV_PHRASES, false);
        let mut merged_tw_p = tw_vp;
        merged_tw_p.extend(tw_rp);
        let mut merged_tw_c = tw_vc;
        merged_tw_c.extend(tw_rc);

        let (ts_p, ts_p_c) = load_dict(TS_PHRASES, false);
        let (ts_c_p, ts_c) = load_dict(TS_CHARACTERS, false);
        let mut merged_ts_p = ts_c_p;
        merged_ts_p.extend(ts_p);
        let mut merged_ts_c = ts_c;
        merged_ts_c.extend(ts_p_c);

        let (gp, gc) = load_dict(POE2_GLOSSARY, false);

        Self {
            tw_rev: DictStage::new(merged_tw_p, merged_tw_c),
            ts: DictStage::new(merged_ts_p, merged_ts_c),
            glossary: DictStage::new(gp, gc),
            use_glossary,
        }
    }

    pub fn convert(&self, text: &str) -> Result<String, String> {
        if text.is_empty() {
            return Ok(String::new());
        }
        let mut res = self.ts.convert(&self.tw_rev.convert(text));
        if self.use_glossary {
            res = self.glossary.convert(&res);
        }
        if res.chars().count() != text.chars().count() && u16_len(&res) != u16_len(text) {
            return Err("UTF-16LE length changed during T2S conversion".to_string());
        }
        Ok(res)
    }
}

#[inline]
fn is_cjk_cp(cp: u32) -> bool {
    (0x3400..=0x9FFF).contains(&cp)
}

#[inline]
fn is_allowed_text_cp(cp: u32) -> bool {
    ((0x20..=0x10_FFFF).contains(&cp) || cp == 9 || cp == 10 || cp == 13)
        && !(0xD800..=0xDFFF).contains(&cp)
}

/// Converts Traditional Chinese strings in a `.datc64` (UTF-16LE) or `.datcl64` (UTF-32LE)
/// table into Simplified Chinese while preserving exact byte length and binary uint64/uint32 pointers.
pub fn convert_dat_sc(
    conv: &OpenCcT2S,
    data: &[u8],
    is_datcl: bool,
) -> Result<(Vec<u8>, usize), String> {
    let Some(marker) = data.windows(8).position(|w| w == [0xBB; 8]) else {
        return Ok((data.to_vec(), 0));
    };
    let head = &data[..marker + 8];
    let var = &data[marker + 8..];

    if is_datcl {
        let rem = var.len() % 4;
        let body = &var[..var.len() - rem];
        let tail = &var[var.len() - rem..];
        let n4 = body.len() / 4;
        if n4 == 0 {
            return Ok((data.to_vec(), 0));
        }
        // Fast scan: check if any potential UTF-32LE CJK unit exists
        let has_any_cjk_byte = body
            .chunks_exact(4)
            .any(|c| c[2] == 0 && c[3] == 0 && (0x34..=0x9F).contains(&c[1]));
        if !has_any_cjk_byte {
            return Ok((data.to_vec(), 0));
        }

        let mut units: Vec<u32> = body
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();

        let mut sc_cnt = 0usize;
        let mut changed = false;
        let mut memo: HashMap<Vec<u32>, (Vec<u32>, usize)> = HashMap::new();
        let mut idx = 0usize;
        while idx < n4 {
            if units[idx] == 0 {
                idx += 1;
                continue;
            }
            let mut j = idx + 1;
            while j < n4 && units[j] != 0 {
                j += 1;
            }
            let run_len = j - idx;
            if run_len >= 2 && !(run_len == 2 && units[idx + 1] < 0x20) {
                let slice = &units[idx..j];
                let mut has_cjk = false;
                let mut valid = true;
                for &cp in slice {
                    if is_cjk_cp(cp) {
                        has_cjk = true;
                    } else if !is_allowed_text_cp(cp) {
                        valid = false;
                        break;
                    }
                }
                if has_cjk && valid {
                    let hit = if let Some(cached) = memo.get(slice) {
                        cached.clone()
                    } else {
                        let s: String = slice.iter().filter_map(|&cp| char::from_u32(cp)).collect();
                        let ns = conv.convert(&s)?;
                        let new_units: Vec<u32> = ns.chars().map(|c| c as u32).collect();
                        if new_units.len() != run_len {
                            return Err("UTF-32LE length changed during T2S conversion".into());
                        }
                        let diff_n = slice
                            .iter()
                            .zip(new_units.iter())
                            .filter(|(a, b)| a != b)
                            .count();
                        let entry = (new_units, diff_n);
                        memo.insert(slice.to_vec(), entry.clone());
                        entry
                    };
                    if hit.1 > 0 {
                        units[idx..j].copy_from_slice(&hit.0);
                        sc_cnt += hit.1;
                        changed = true;
                    }
                }
            }
            idx = j + 1;
        }
        if !changed {
            return Ok((data.to_vec(), 0));
        }
        let mut out = Vec::with_capacity(data.len());
        out.extend_from_slice(head);
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out.extend_from_slice(tail);
        debug_assert_eq!(out.len(), data.len());
        return Ok((out, sc_cnt));
    }

    // .datc64: UTF-16LE strings mixed with 8-byte uint64 pointers/row-IDs
    let rem = var.len() % 2;
    let body = &var[..var.len() - rem];
    let tail = &var[var.len() - rem..];
    let n2 = body.len() / 2;
    if n2 == 0 {
        return Ok((data.to_vec(), 0));
    }
    let mut units: Vec<u16> = body
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();

    let mut sc_cnt = 0usize;
    let mut changed = false;
    let mut memo: HashMap<Vec<u16>, (Vec<u16>, usize)> = HashMap::new();
    let mut idx = 0usize;
    while idx < n2 {
        if units[idx] == 0 {
            idx += 1;
            continue;
        }
        let mut j = idx + 1;
        while j < n2 && units[j] != 0 {
            j += 1;
        }
        let run_len = j - idx;
        // Count trailing extra 0x0000 units beyond the first 0x0000 separator (matching Python `ea`)
        let mut ea = 0usize;
        if j < n2 {
            let mut z = j + 1;
            while z < n2 && units[z] == 0 {
                ea += 1;
                z += 1;
            }
        }
        if !((run_len == 1 && ea != 1)
            || (run_len == 2 && units[idx + 1] < 0x100 && ea >= 1)
            || (run_len == 2 && units[idx + 1] < 0x20))
        {
            let slice = &units[idx..j];
            let mut has_cjk = false;
            let mut valid = true;
            for &u in slice {
                if is_cjk_cp(u as u32) {
                    has_cjk = true;
                } else if !is_allowed_text_cp(u as u32) {
                    valid = false;
                    break;
                }
            }
            if has_cjk && valid {
                let hit = if let Some(cached) = memo.get(slice) {
                    cached.clone()
                } else {
                    let s = String::from_utf16_lossy(slice);
                    let ns = conv.convert(&s)?;
                    let new_units: Vec<u16> = ns.encode_utf16().collect();
                    if new_units.len() != run_len {
                        return Err("UTF-16LE length changed during T2S conversion".into());
                    }
                    let diff_n = s.chars().zip(ns.chars()).filter(|(a, b)| a != b).count();
                    let entry = (new_units, diff_n);
                    memo.insert(slice.to_vec(), entry.clone());
                    entry
                };
                if hit.1 > 0 {
                    units[idx..j].copy_from_slice(&hit.0);
                    sc_cnt += hit.1;
                    changed = true;
                }
            }
        }
        idx = j + 1;
    }

    if !changed {
        return Ok((data.to_vec(), 0));
    }
    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(head);
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out.extend_from_slice(tail);
    debug_assert_eq!(out.len(), data.len());
    Ok((out, sc_cnt))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t2s_samples_match_exact_python_output_and_length() {
        let conv = OpenCcT2S::new(false);
        let cases = [
            ("流亡黯道 2 · 繁體中文", "流亡黯道 2 · 繁体中文"),
            (
                "永凍弩箭、分裂彈藥、冰川瀑布",
                "永冻弩箭、分裂弹药、冰川瀑布",
            ),
            (
                "點擊「一鍵漢化」後自動備份並驗證完整性",
                "点击「一键汉化」后自动备份并验证完整性",
            ),
            (
                "裝備詞綴：+25% 暴擊率與移動速度",
                "装备词缀：+25% 暴击率与移动速度",
            ),
            (
                "發動技能後於乾坤之間產生護盾，什麼時候都能使用",
                "发动技能后于乾坤之间产生护盾，什么时候都能使用",
            ),
            (
                "一目瞭然，這隻怪物已經死了，裏面有神聖石與崇高石",
                "一目了然，这只怪物已经死了，里面有神圣石与崇高石",
            ),
        ];
        for (src, want) in cases {
            let got = conv.convert(src).unwrap();
            assert_eq!(got, want);
            assert_eq!(u16_len(&got), u16_len(src));
        }

        let conv_gloss = OpenCcT2S::new(true);
        assert_eq!(
            conv_gloss.convert("流亡黯道 絲克瑪 篩選器").unwrap(),
            "流放之路 塞凯玛 过滤器"
        );
    }

    #[test]
    fn datc64_pointer_guards_keep_binary_uint64_untouched() {
        let conv = OpenCcT2S::new(false);
        let mut dat = vec![1, 0, 0, 0]; // rows=1
        dat.extend_from_slice(&[0xBB; 8]); // var marker
                                           // Append binary uint64 whose low 16 bits happens to encode a TC CJK char '龍' (0x9F8D) + 0,0,0
        dat.extend_from_slice(&0x9F8Du64.to_le_bytes());
        // Followed by real 1-char string '龍' with 1 trailing zero u16 (total 2 x u16 zeros = 4 bytes)
        dat.extend_from_slice(&0x9F8Du16.to_le_bytes());
        dat.extend_from_slice(&[0, 0, 0, 0]);
        let (out, cnt) = convert_dat_sc(&conv, &dat, false).unwrap();
        assert_eq!(cnt, 1);
        // First uint64 preserved untouched!
        assert_eq!(&out[12..20], &0x9F8Du64.to_le_bytes());
        // Real 1-char string converted 龍 -> 龙 (0x9F99)
        assert_eq!(&out[20..22], &0x9F99u16.to_le_bytes());
    }
}
