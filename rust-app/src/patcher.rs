use crate::config::{normalize_patch_opts, PatchOpts};
use crate::ooz::{build_raw_bundle, decompress_bundle};
use crate::opencc_t2s::{convert_dat_sc, OpenCcT2S};
use crate::poe_bundle::{
    decode_utf16le, encode_utf16le, entry_at, extract_many, hash_path, lookup_files,
    parse_index_header, scan_index_paths, Archive, FileEntry, GgpkReader, IndexHeader,
};
use crate::uimerge::{merge_uisettings, validate_uisettings};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

const HOST_BUNDLE_DEFAULT: &str = "Folders/data/36/statdescriptions";
const TW_PREFIX: &str = "data/balance/traditional chinese/";

pub struct PatchJobConfig {
    pub steam_mode: bool,
    pub game_dir: PathBuf,
    /// Staging dir (Steam) or `.patchtest` GGPK path (Standalone). MUST end with `.patchtest`.
    pub target: PathBuf,
    /// Backup dir overlay (Steam `Some(.poe2zh-official)` when already localized).
    pub source_overlay: Option<PathBuf>,
    pub sc_mode: bool,
    pub opts: PatchOpts,
}

fn quest_font_sizes(qf: &str) -> Option<(u32, u32)> {
    match qf {
        "std" => None,
        "xl" => Some((42, 38)),
        _ => Some((38, 36)),
    }
}

struct PatchLogger<'a> {
    t0: Instant,
    file: File,
    emit: &'a (dyn Fn(String) + Send + Sync),
}

impl<'a> PatchLogger<'a> {
    fn new(log_file_path: &Path, emit: &'a (dyn Fn(String) + Send + Sync)) -> Result<Self, String> {
        if let Some(parent) = log_file_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let file = File::create(log_file_path).map_err(|e| e.to_string())?;
        Ok(Self {
            t0: Instant::now(),
            file,
            emit,
        })
    }

    fn log(&mut self, msg: impl AsRef<str>) {
        let secs = self.t0.elapsed().as_secs_f64();
        let line = format!("[{:5.1}s] {}", secs, msg.as_ref());
        let _ = writeln!(self.file, "{}", line);
        let _ = self.file.flush();
        if !line.contains("sample:") && !line.contains("first block:") {
            (self.emit)(format!("  {}", line));
        }
    }

    fn plain(&mut self, line: impl AsRef<str>) {
        let s = line.as_ref();
        let _ = writeln!(self.file, "{}", s);
        let _ = self.file.flush();
        if !s.contains("sample:") && !s.contains("first block:") {
            (self.emit)(format!("  {}", s));
        }
    }
}

#[inline]
fn punct_swap(c: char) -> Option<char> {
    match c {
        '）' => Some(')'),
        '（' => Some('('),
        '，' => Some(','),
        '。' => Some('.'),
        '、' => Some(','),
        '．' => Some('.'),
        '？' => Some('?'),
        '！' => Some('!'),
        '：' => Some(':'),
        '；' => Some(';'),
        '－' => Some('-'),
        '「' => Some('“'),
        '」' => Some('”'),
        '《' => Some('«'),
        '》' => Some('»'),
        '\u{3000}' => Some(' '),
        _ => None,
    }
}

fn shown_prev(chars: &[char], i: usize) -> Option<char> {
    let mut j_opt = i.checked_sub(1);
    while let Some(j) = j_opt {
        let c = chars[j];
        if c == ']' || c == '}' {
            j_opt = j.checked_sub(1);
            continue;
        }
        if c == '>' {
            let Some(k) = chars[..j].iter().rposition(|&ch| ch == '<') else {
                return Some(c);
            };
            let mut m = k;
            while m > 0 && chars[m - 1] == '<' {
                m -= 1;
            }
            j_opt = m.checked_sub(1);
            continue;
        }
        return Some(c);
    }
    None
}

fn fix_text(s: &str) -> (String, usize) {
    if !s.chars().any(|c| punct_swap(c).is_some()) {
        return (s.to_string(), 0);
    }
    let orig: Vec<char> = s.chars().collect();
    let mut out = orig.clone();
    let mut n = 0usize;

    for i in 1..out.len() {
        let c = orig[i];
        if let Some(sw) = punct_swap(c) {
            if out[i] == c {
                if let Some(p) = shown_prev(&orig, i) {
                    if ('!'..='~').contains(&p) {
                        out[i] = sw;
                        n += 1;
                    }
                }
            }
        }
    }

    let mut stack_paren = Vec::new();
    let mut stack_corner = Vec::new();
    let mut stack_angle = Vec::new();
    for (i, &c) in orig.iter().enumerate() {
        match c {
            '（' => stack_paren.push(i),
            '「' => stack_corner.push(i),
            '《' => stack_angle.push(i),
            '）' => {
                if let Some(j) = stack_paren.pop() {
                    if (out[i] != orig[i]) != (out[j] != orig[j]) {
                        out[i] = punct_swap(orig[i]).unwrap();
                        out[j] = punct_swap(orig[j]).unwrap();
                        n += 1;
                    }
                }
            }
            '」' => {
                if let Some(j) = stack_corner.pop() {
                    if (out[i] != orig[i]) != (out[j] != orig[j]) {
                        out[i] = punct_swap(orig[i]).unwrap();
                        out[j] = punct_swap(orig[j]).unwrap();
                        n += 1;
                    }
                }
            }
            '》' => {
                if let Some(j) = stack_angle.pop() {
                    if (out[i] != orig[i]) != (out[j] != orig[j]) {
                        out[i] = punct_swap(orig[i]).unwrap();
                        out[j] = punct_swap(orig[j]).unwrap();
                        n += 1;
                    }
                }
            }
            _ => {}
        }
    }

    if n == 0 {
        return (s.to_string(), 0);
    }
    (out.into_iter().collect(), n)
}

#[inline]
fn is_cjk(c: char) -> bool {
    ('\u{3400}'..='\u{9FFF}').contains(&c)
}

#[inline]
fn is_valid_dat_text_u16(u: u16) -> bool {
    !(0xD800..=0xDFFF).contains(&u) && (u >= 0x20 || u == 9 || u == 10 || u == 13)
}

fn fix_dat(
    data: &[u8],
    is_datcl: bool,
    conv: Option<&OpenCcT2S>,
) -> Result<(Vec<u8>, usize, usize), String> {
    let (cur, sc_cnt) = if let Some(c) = conv {
        convert_dat_sc(c, data, is_datcl)?
    } else {
        (data.to_vec(), 0)
    };
    if is_datcl {
        return Ok((cur, 0, sc_cnt));
    }
    let Some(marker) = cur.windows(8).position(|w| w == [0xBB; 8]) else {
        return Ok((cur, 0, sc_cnt));
    };
    let head = &cur[..marker + 8];
    let var = &cur[marker + 8..];
    let rem = var.len() % 2;
    let body = &var[..var.len() - rem];
    let tail = &var[var.len() - rem..];
    let n2 = body.len() / 2;
    if n2 == 0 {
        return Ok((cur, 0, sc_cnt));
    }

    let mut units: Vec<u16> = body
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let mut punct_n = 0usize;
    let mut changed = false;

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
        let slice = &units[idx..j];
        let has_cjk = slice.iter().any(|&u| (0x4E00..=0x9FFF).contains(&u));
        let has_punct = slice
            .iter()
            .any(|&u| char::from_u32(u as u32).and_then(punct_swap).is_some());
        if has_cjk && has_punct && slice.iter().all(|&u| is_valid_dat_text_u16(u)) {
            let seg = String::from_utf16_lossy(slice);
            let (fixed, c) = fix_text(&seg);
            if c > 0 {
                let new_u16: Vec<u16> = fixed.encode_utf16().collect();
                if new_u16.len() == slice.len() {
                    units[idx..j].copy_from_slice(&new_u16);
                    punct_n += c;
                    changed = true;
                }
            }
        }
        idx = j + 1;
    }

    if !changed {
        return Ok((cur, 0, sc_cnt));
    }
    let mut out = Vec::with_capacity(cur.len());
    out.extend_from_slice(head);
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out.extend_from_slice(tail);
    debug_assert_eq!(out.len(), cur.len());
    Ok((out, punct_n, sc_cnt))
}

fn mark_main_quests(data: &[u8], is_datcl: bool, prefix: &str) -> (Vec<u8>, usize) {
    let Some(mi) = data.windows(8).position(|w| w == [0xBB; 8]) else {
        return (data.to_vec(), 0);
    };
    if mi < 4 {
        return (data.to_vec(), 0);
    }
    let rows = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
    if rows == 0 || (mi - 4) % rows != 0 {
        return (data.to_vec(), 0);
    }
    let width = (mi - 4) / rows;
    if width < 40 {
        return (data.to_vec(), 0);
    }
    let step = if is_datcl { 4usize } else { 2usize };
    let mut head = data[..mi + 8].to_vec();
    let mut var = data[mi + 8..].to_vec();
    if var.len() % step != 0 {
        return (data.to_vec(), 0);
    }

    let read_str = |var_buf: &[u8], ptr: u64| -> Option<String> {
        if ptr < 8 {
            return None;
        }
        let off = (ptr - 8) as usize;
        if off >= var_buf.len() || off % step != 0 {
            return None;
        }
        let mut end = off;
        if is_datcl {
            while end + 4 <= var_buf.len() && &var_buf[end..end + 4] != b"\x00\x00\x00\x00" {
                end += 4;
            }
            if end + 4 > var_buf.len() {
                return None;
            }
            let units: Vec<u32> = var_buf[off..end]
                .chunks_exact(4)
                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            Some(units.into_iter().filter_map(char::from_u32).collect())
        } else {
            while end + 2 <= var_buf.len() && &var_buf[end..end + 2] != b"\x00\x00" {
                end += 2;
            }
            if end + 2 > var_buf.len() {
                return None;
            }
            Some(decode_utf16le(&var_buf[off..end]))
        }
    };

    for r in 0..rows {
        let ro = 4 + r * width;
        let p0 = u64::from_le_bytes(head[ro..ro + 8].try_into().unwrap());
        let p1 = u64::from_le_bytes(head[ro + 12..ro + 20].try_into().unwrap());
        if read_str(&var, p0).is_none() || read_str(&var, p1).is_none() || head[ro + 33] > 16 {
            return (data.to_vec(), 0);
        }
    }

    let mut remap: HashMap<u64, u64> = HashMap::new();
    let mut marked = 0usize;
    let pad_len = step * 2;
    for r in 0..rows {
        let ro = 4 + r * width;
        if head[ro + 33] != 0 {
            continue;
        }
        let old_ptr = u64::from_le_bytes(head[ro + 12..ro + 20].try_into().unwrap());
        if let Some(&new_ptr) = remap.get(&old_ptr) {
            head[ro + 12..ro + 20].copy_from_slice(&new_ptr.to_le_bytes());
            marked += 1;
            continue;
        }
        let Some(name) = read_str(&var, old_ptr) else {
            continue;
        };
        if name.is_empty()
            || name.starts_with("WIP")
            || name.starts_with("[DNT]")
            || name.starts_with(prefix)
        {
            continue;
        }
        let new_ptr = (var.len() + 8) as u64;
        let marked_name = format!("{}{}", prefix, name);
        if is_datcl {
            for ch in marked_name.chars() {
                var.extend_from_slice(&(ch as u32).to_le_bytes());
            }
        } else {
            var.extend_from_slice(&encode_utf16le(&marked_name));
        }
        var.resize(var.len() + pad_len, 0);
        remap.insert(old_ptr, new_ptr);
        head[ro + 12..ro + 20].copy_from_slice(&new_ptr.to_le_bytes());
        marked += 1;
    }

    let mut out = head;
    out.extend_from_slice(&var);
    (out, marked)
}

fn patch_csd(text: &str, conv: Option<&OpenCcT2S>) -> Result<(String, usize), String> {
    let lines: Vec<&str> = text.split("\r\n").collect();
    let n = lines.len();
    let mut out: Vec<String> = Vec::with_capacity(n);
    let mut i = 0usize;
    let mut swapped = 0usize;

    while i < n {
        let line = lines[i];
        if line.starts_with("description") && i + 1 < n {
            out.push(line.to_string());
            out.push(lines[i + 1].to_string());
            i += 2;
            let mut j = i;
            while j < n && lines[j].starts_with('\t') {
                j += 1;
            }
            let body = &lines[i..j];
            let mut k = 0usize;
            while k < body.len() && !body[k].starts_with("\tlang \"") {
                k += 1;
            }
            let english = &body[..k];
            let rest = &body[k..];
            let mut tw_slice: Option<&[&str]> = None;
            for s in 0..rest.len() {
                if rest[s] == "\tlang \"Traditional Chinese\"" {
                    let mut e = s + 1;
                    while e < rest.len() && !rest[e].starts_with("\tlang \"") {
                        e += 1;
                    }
                    tw_slice = Some(&rest[s + 1..e]);
                    break;
                }
            }
            if let Some(tw) = tw_slice {
                for l in tw {
                    if let Some(c) = conv {
                        out.push(c.convert(l)?);
                    } else {
                        out.push((*l).to_string());
                    }
                }
                swapped += 1;
            } else {
                for l in english {
                    out.push((*l).to_string());
                }
            }
            for l in rest {
                out.push((*l).to_string());
            }
            i = j;
        } else {
            out.push(line.to_string());
            i += 1;
        }
    }
    Ok((out.join("\r\n"), swapped))
}

fn patch_uisettings(
    en_raw: &[u8],
    tw_raw: &[u8],
    has_sc_semibold: bool,
    sc_mode: bool,
    opts: &PatchOpts,
) -> Result<(Vec<u8>, usize, usize, String), String> {
    let en_ui = decode_utf16le(en_raw);
    let tw_ui = decode_utf16le(tw_raw);

    let probs_en = validate_uisettings(&en_ui);
    if !probs_en.is_empty() {
        return Err(format!(
            "官方英文 UISettings.xml 未通过字体检查：{}",
            probs_en.first().unwrap_or(&String::new())
        ));
    }

    let (mut new_ui, n_rep, n_ins, n_unpl) = merge_uisettings(&en_ui, &tw_ui);
    if n_unpl > 0 {
        return Err(format!("合并 UISettings.xml 失败：unplaced={}", n_unpl));
    }

    if sc_mode {
        let sc_font_file = if opts.font_bold && has_sc_semibold {
            "Art/2DArt/Fonts/NotoSansSC-SemiBold.ttf"
        } else {
            "Art/2DArt/Fonts/NotoSansSC-Regular.ttf"
        };
        if !new_ui.contains(r#"id="NotoSansSC""#) {
            let inst_sc = format!(
                "<InstalledFont id=\"NotoSansSC\"       \t\t\t\ttypeface=\"Noto Sans SC\"                         \t\t\tvalue=\"{}\"/>",
                sc_font_file
            );
            static RE_TC: OnceLock<Regex> = OnceLock::new();
            static RE_FB: OnceLock<Regex> = OnceLock::new();
            let re_tc = RE_TC.get_or_init(|| {
                Regex::new(r#"(<InstalledFont\b[^>]*\bid="NotoSansCJKTC"[^>]*/>)"#).unwrap()
            });
            let re_fb = RE_FB.get_or_init(|| Regex::new(r"(<FallbackFont\b)").unwrap());
            if re_tc.is_match(&new_ui) {
                let rep = format!("$1\r\n\t{}", inst_sc);
                new_ui = re_tc.replace(&new_ui, rep.as_str()).into_owned();
            } else {
                let rep = format!("{}\r\n\t$1", inst_sc);
                new_ui = re_fb.replace(&new_ui, rep.as_str()).into_owned();
            }
        }

        static RE_FALLBACK: OnceLock<Regex> = OnceLock::new();
        static RE_TF: OnceLock<Regex> = OnceLock::new();
        let re_fb = RE_FALLBACK.get_or_init(|| {
            Regex::new(r#"(<FallbackFont\b[^>]*\bid="(?:CJK|Any)"[^>]*\bfonts=")([^"]*)(")"#)
                .unwrap()
        });
        new_ui = re_fb
            .replace_all(&new_ui, |caps: &regex::Captures| {
                let cur = &caps[2];
                if cur.contains("Noto Sans SC") {
                    caps[0].to_string()
                } else {
                    format!("{}Noto Sans SC,{}{}", &caps[1], cur, &caps[3])
                }
            })
            .into_owned();

        let re_tf = RE_TF.get_or_init(|| {
            Regex::new(r#"(<Font\b[^>]*\btypeface=")Noto Sans CJK TC(")"#).unwrap()
        });
        new_ui = re_tf
            .replace_all(&new_ui, "${1}Noto Sans SC${2}")
            .into_owned();

        if let Some((title_sz, info_sz)) = quest_font_sizes(&opts.quest_font) {
            static RE_QT: OnceLock<Regex> = OnceLock::new();
            static RE_QI: OnceLock<Regex> = OnceLock::new();
            let re_qt = RE_QT.get_or_init(|| {
                Regex::new(r#"(<Font\b[^>]*\bid="QuestDisplayTitleMKB"[^>]*\bsize=")\d+(")"#)
                    .unwrap()
            });
            let re_qi = RE_QI.get_or_init(|| {
                Regex::new(r#"(<Font\b[^>]*\bid="QuestDisplayInfoMKB"[^>]*\bsize=")\d+(")"#)
                    .unwrap()
            });
            new_ui = re_qt
                .replace(&new_ui, format!("${{1}}{}${{2}}", title_sz).as_str())
                .into_owned();
            new_ui = re_qi
                .replace(&new_ui, format!("${{1}}{}${{2}}", info_sz).as_str())
                .into_owned();
        }
    }

    let probs = validate_uisettings(&new_ui);
    if !probs.is_empty() {
        return Err(format!(
            "合并后的 UISettings.xml 校验失败（会导致游戏闪退）：{}",
            probs[0]
        ));
    }
    if en_ui.starts_with('\u{FEFF}') && !new_ui.starts_with('\u{FEFF}') {
        new_ui.insert(0, '\u{FEFF}');
    }
    let font_desc = if sc_mode {
        if opts.font_bold {
            "Noto Sans SC SemiBold"
        } else {
            "Noto Sans SC"
        }
    } else {
        "Noto Sans CJK TC"
    };
    Ok((
        encode_utf16le(&new_ui),
        n_rep,
        n_ins,
        format!(
            "uisettings: official tw overlay merged ({} replaced, {} blocks inserted, font={}, questFont={}), font check OK",
            n_rep,
            n_ins,
            font_desc,
            if sc_mode { opts.quest_font.as_str() } else { "std" }
        ),
    ))
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("已手动取消".to_string())
    } else {
        Ok(())
    }
}

pub fn run_patch_and_verify(
    cfg: &PatchJobConfig,
    log_file_path: &Path,
    emit: &(dyn Fn(String) + Send + Sync),
    cancel: &AtomicBool,
) -> Result<(), String> {
    if cfg
        .target
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| !s.ends_with(".patchtest"))
        .unwrap_or(true)
    {
        return Err("refusing: target must end with .patchtest".to_string());
    }

    let opts = normalize_patch_opts(cfg.opts.clone());
    let conv = cfg.sc_mode.then(|| OpenCcT2S::new(opts.glossary));
    let mut logger = PatchLogger::new(log_file_path, emit)?;

    check_cancel(cancel)?;
    let mut arc = if cfg.steam_mode {
        Archive::open(&cfg.game_dir, cfg.source_overlay.as_deref())?
    } else {
        Archive::open(&cfg.target, None)?
    };
    let idx_raw = arc.read_file("Bundles2/_.index.bin")?;
    let mut idx = decompress_bundle(&idx_raw)?;
    let hdr = parse_index_header(&idx)?;
    let needed_subs: [&[u8]; 4] = [
        b"traditional chinese",
        b"statdescriptions/",
        b"metadata/ui/uisettings",
        b"art/2dart/fonts/",
    ];
    let paths = scan_index_paths(&idx, &hdr, Some(&needed_subs))?;
    logger.log(format!("index {} bytes", idx.len()));
    check_cancel(cancel)?;

    let mut tw_tables = Vec::new();
    let mut csd_paths = Vec::new();
    for p in &paths {
        let low = p.to_ascii_lowercase();
        if low.starts_with(TW_PREFIX) {
            let enp = format!("data/balance/{}", &p[TW_PREFIX.len()..]);
            tw_tables.push((p.clone(), enp));
        } else if low.starts_with("data/statdescriptions/") && low.ends_with(".csd") {
            csd_paths.push(p.clone());
        }
    }

    let en_ui_path = "metadata/ui/uisettings.xml".to_string();
    let tw_ui_path = "metadata/ui/uisettings.traditional chinese.xml".to_string();
    let sc_semibold_path = "art/2dart/fonts/notosanssc-semibold.ttf".to_string();

    let mut req_paths = Vec::with_capacity(tw_tables.len() * 2 + csd_paths.len() + 3);
    for (twp, enp) in &tw_tables {
        req_paths.push(twp.clone());
        req_paths.push(enp.clone());
    }
    for p in &csd_paths {
        req_paths.push(p.clone());
    }
    req_paths.push(en_ui_path.clone());
    req_paths.push(tw_ui_path.clone());
    if cfg.sc_mode && opts.font_bold {
        req_paths.push(sc_semibold_path.clone());
    }
    // Mac 客户端没有 Mercenary 类，加载 ExileMercenary 会 abort。
    let exile_merc = [
        "metadata/monsters/rogueexiles/strdex/exilemercenary1.ot".to_string(),
        "metadata/monsters/rogueexiles/strdex/exilemercenary2.ot".to_string(),
    ];
    for p in &exile_merc {
        req_paths.push(p.clone());
    }

    let mut wanted_hashes = HashSet::with_capacity(req_paths.len() + 4);
    for p in &req_paths {
        wanted_hashes.insert(hash_path(p));
    }
    let files = lookup_files(&idx, &hdr, &wanted_hashes);
    let extracted = extract_many(&mut arc, &hdr, &files, &req_paths)?;
    check_cancel(cancel)?;

    let mut patched: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (twp, enp) in &tw_tables {
        let Some(a) = extracted.get(enp) else {
            logger.log(format!("SKIP table (not stored locally): {}", enp));
            continue;
        };
        let Some(b) = extracted.get(twp) else {
            logger.log(format!("SKIP table (not stored locally): {}", enp));
            continue;
        };
        if a.len() < 12 || b.len() < 12 {
            continue;
        }
        let ra = u32::from_le_bytes([a[0], a[1], a[2], a[3]]) as usize;
        let rb = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
        let ma = a.windows(8).position(|w| w == [0xBB; 8]).unwrap_or(0);
        let mb = b.windows(8).position(|w| w == [0xBB; 8]).unwrap_or(0);
        let wa = ma.saturating_sub(4) / ra.max(1);
        let wb = mb.saturating_sub(4) / rb.max(1);
        if ra == rb && wa == wb {
            patched.insert(enp.clone(), b.clone());
        } else {
            logger.log(format!(
                "SKIP table (shape differs en={}/{} tw={}/{}): {}",
                ra, wa, rb, wb, enp
            ));
        }
    }
    logger.log(format!("tables: {}", patched.len()));

    let en_ui_raw = extracted
        .get(&en_ui_path)
        .ok_or("找不到英文 metadata/ui/uisettings.xml")?;
    let tw_ui_raw = extracted
        .get(&tw_ui_path)
        .ok_or("找不到繁中 metadata/ui/uisettings.traditional chinese.xml")?;
    let has_semibold = extracted.contains_key(&sc_semibold_path);
    let (ui_bytes, _rep, _ins, ui_msg) =
        patch_uisettings(en_ui_raw, tw_ui_raw, has_semibold, cfg.sc_mode, &opts)?;
    patched.insert(en_ui_path.clone(), ui_bytes);
    logger.log(ui_msg);
    check_cancel(cancel)?;

    let mut tot_sw = 0usize;
    let mut csd_count = 0usize;
    for p in &csd_paths {
        let Some(raw) = extracted.get(p) else {
            continue;
        };
        let t = decode_utf16le(raw);
        if !t.contains("\tlang \"Traditional Chinese\"") {
            continue;
        }
        let (nt, sw) = patch_csd(&t, conv.as_ref())?;
        if sw > 0 {
            patched.insert(p.clone(), encode_utf16le(&nt));
            tot_sw += sw;
            csd_count += 1;
        }
    }
    logger.log(format!(
        "csd files: {} blocks swapped: {}",
        csd_count, tot_sw
    ));
    let merc_cls = encode_utf16le("class = \"Mercenary\"");
    let sorc_cls = encode_utf16le("class = \"Sorceress\"");
    let (from_cls, to_cls) = if opts.crash_compat {
        (&merc_cls, &sorc_cls)
    } else {
        (&sorc_cls, &merc_cls)
    };
    for p in &exile_merc {
        let Some(raw) = extracted.get(p) else {
            continue;
        };
        if let Some(at) = raw.windows(from_cls.len()).position(|w| w == from_cls.as_slice()) {
            let mut nd = raw.clone();
            nd[at..at + from_cls.len()].copy_from_slice(to_cls);
            patched.insert(p.clone(), nd);
            logger.log(format!(
                "闪退兼容：{} 职业改为 {}",
                p,
                if opts.crash_compat { "Sorceress" } else { "Mercenary" }
            ));
        } else if opts.crash_compat && raw.windows(to_cls.len()).any(|w| w == to_cls.as_slice()) {
            patched.insert(p.clone(), raw.clone());
            logger.log(format!("闪退兼容：{} 已是 Sorceress", p));
        }
    }
    let total_mb: f64 = patched.values().map(Vec::len).sum::<usize>() as f64 / 1e6;
    logger.log(format!(
        "total patched files: {} bytes: {:.1} MB",
        patched.len(),
        total_mb
    ));
    check_cancel(cancel)?;

    // Punctuation fix, OpenCC T2S, and optional ★★ main quest markers
    let mut tot_p = 0usize;
    let mut tot_sc = 0usize;
    let mut tot_mq = 0usize;
    let keys: Vec<String> = patched.keys().cloned().collect();
    for k in keys {
        check_cancel(cancel)?;
        let data = patched.get(&k).unwrap().clone();
        let low = k.to_ascii_lowercase();
        if low.ends_with(".csd") {
            let t = decode_utf16le(&data);
            let (fixed, c) = fix_text(&t);
            if c > 0 {
                let nb = encode_utf16le(&fixed);
                if nb.len() != data.len() {
                    return Err(format!("csd byte length changed: {}", k));
                }
                patched.insert(k, nb);
                tot_p += c;
            }
        } else if low.ends_with(".datc64") || low.ends_with(".datcl64") {
            let is_datcl = low.ends_with(".datcl64");
            let (mut nd, c, scc) = fix_dat(&data, is_datcl, conv.as_ref())?;
            if nd.len() != data.len() {
                return Err(format!("table byte length changed: {}", k));
            }
            tot_sc += scc;
            tot_p += c;
            if cfg.sc_mode
                && opts.mark_main_quests
                && (low == "data/balance/quest.datc64" || low == "data/balance/quest.datcl64")
            {
                let (marked_bytes, mq) = mark_main_quests(&nd, is_datcl, "★★");
                nd = marked_bytes;
                tot_mq += mq;
            }
            patched.insert(k, nd);
        }
    }
    if cfg.sc_mode {
        logger.log(format!(
            "opencc t2s chars converted in tables: {} (glossary={})",
            tot_sc,
            if opts.glossary { "on" } else { "off" }
        ));
        if opts.mark_main_quests {
            logger.log(format!("main quests marked with ★★: {}", tot_mq));
        } else {
            logger.log("main quest ★★ marking: off");
        }
    }
    logger.log(format!("punctuation swapped after ASCII: {}", tot_p));
    check_cancel(cancel)?;

    // Build updated host bundle and _.index.bin
    let mut bundle_by_name: HashMap<String, usize> = HashMap::new();
    for (bi, b) in hdr.bundles.iter().enumerate() {
        bundle_by_name.insert(b.name.clone(), bi);
    }

    let mut host_name = HOST_BUNDLE_DEFAULT.to_string();
    let default_rel = format!("Bundles2/{}.bundle.bin", host_name);
    if !bundle_by_name.contains_key(&host_name) || !arc.find_exists(&default_rel) {
        let mut best: Option<(String, u32)> = None;
        for path in patched.keys() {
            if let Some(ent) = files.get(&hash_path(path)) {
                let bi = ent.bundle_index as usize;
                let meta = &hdr.bundles[bi];
                let rel = format!("Bundles2/{}.bundle.bin", meta.name);
                if arc.find_exists(&rel) {
                    let take = best
                        .as_ref()
                        .map(|(_, sz)| meta.uncompressed_size < *sz)
                        .unwrap_or(true);
                    if take {
                        best = Some((meta.name.clone(), meta.uncompressed_size));
                    }
                }
            }
        }
        host_name = best.ok_or("找不到可作为宿主的本地 Bundles2 分包")?.0;
    }
    logger.log(format!("host bundle: {}", host_name));

    let host_bi = *bundle_by_name
        .get(&host_name)
        .ok_or_else(|| format!("index 缺少宿主分包 {}", host_name))?;
    let host_meta = &hdr.bundles[host_bi];
    let mut host_data =
        decompress_bundle(&arc.read_file(&format!("Bundles2/{}.bundle.bin", host_name))?)?;
    if host_meta.uncompressed_size as usize != host_data.len() {
        return Err("host bundle size mismatch with index".into());
    }

    for (path, data) in &patched {
        let h = hash_path(path);
        let ent = files
            .get(&h)
            .ok_or_else(|| format!("index 缺少路径条目 {}", path))?;
        let off = host_data.len() as u32;
        let sz = data.len() as u32;
        host_data.extend_from_slice(data);
        let fp = ent.entry_offset + 8;
        idx[fp..fp + 4].copy_from_slice(&(host_bi as u32).to_le_bytes());
        idx[fp + 4..fp + 8].copy_from_slice(&off.to_le_bytes());
        idx[fp + 8..fp + 12].copy_from_slice(&sz.to_le_bytes());
    }
    let hso = host_meta.size_field_offset;
    idx[hso..hso + 4].copy_from_slice(&(host_data.len() as u32).to_le_bytes());
    logger.log(format!(
        "host bundle uncompressed: {:.1} MB",
        host_data.len() as f64 / 1e6
    ));
    check_cancel(cancel)?;

    let new_host = build_raw_bundle(&host_data, 262_144);
    let new_index = build_raw_bundle(&idx, 262_144);
    if decompress_bundle(&new_host)? != host_data {
        return Err("内置 raw host bundle 自检失败".into());
    }
    if decompress_bundle(&new_index)? != idx {
        return Err("内置 raw index bundle 自检失败".into());
    }
    logger.log(format!(
        "built raw bundles: host {:.1} MB, index {:.1} MB",
        new_host.len() as f64 / 1e6,
        new_index.len() as f64 / 1e6
    ));
    check_cancel(cancel)?;

    let host_rel = format!("Bundles2/{}.bundle.bin", host_name);
    let index_rel = "Bundles2/_.index.bin".to_string();

    if cfg.steam_mode {
        fs::create_dir_all(&cfg.target).map_err(|e| e.to_string())?;
        for (rel, data) in [(&host_rel, &new_host), (&index_rel, &new_index)] {
            let dst = cfg.target.join(rel);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut wf = File::create(&dst).map_err(|e| e.to_string())?;
            wf.write_all(data).map_err(|e| e.to_string())?;
            wf.sync_all().map_err(|e| e.to_string())?;
            logger.log(format!("staged {} size {}", rel, data.len()));
        }
        let manifest = serde_json::json!({
            "host_bundle": host_name,
            "files": [host_rel, index_rel],
            "lang": if cfg.sc_mode { "zhs" } else { "zh" },
        });
        let mpath = cfg.target.join("manifest.json");
        let mut mf = File::create(&mpath).map_err(|e| e.to_string())?;
        mf.write_all(serde_json::to_string_pretty(&manifest).unwrap().as_bytes())
            .map_err(|e| e.to_string())?;
        mf.sync_all().map_err(|e| e.to_string())?;
        logger.log(format!(
            "done; staged 2 files in {}",
            cfg.target.to_string_lossy()
        ));
    } else {
        // Standalone GGPK write phase: append FILE records and update PDIR pointers + hashes
        drop(arc);
        write_ggpk_targets(
            &cfg.target,
            &[(&host_rel, &new_host), (&index_rel, &new_index)],
            &mut logger,
        )?;
    }

    // ── Built-in Verification Phase (writes OVERALL: PASS to log) ──
    check_cancel(cancel)?;
    emit("核对补丁……".to_string());
    verify_patched_output(
        cfg,
        &tw_tables,
        &hdr,
        &idx,
        &extracted,
        &host_name,
        conv.as_ref(),
        &opts,
        &mut logger,
    )?;

    Ok(())
}

fn write_ggpk_targets(
    ggpk_path: &Path,
    targets: &[(&str, &Vec<u8>)],
    logger: &mut PatchLogger<'_>,
) -> Result<(), String> {
    let mut reader = GgpkReader::open(ggpk_path)?;
    let mut chains = Vec::with_capacity(targets.len());
    for &(k, _) in targets {
        chains.push((k, reader.chain(k)?));
    }
    drop(reader);

    let mut wf = OpenOptions::new()
        .read(true)
        .write(true)
        .open(ggpk_path)
        .map_err(|e| e.to_string())?;
    let end = wf.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
    logger.log(format!("ggpk size before: {}", end));

    for (i, &(_, data)) in targets.iter().enumerate() {
        let (k, ref chain) = chains[i];
        let old = &chain[chain.len() - 1].0;
        if &old.tag != b"FILE" {
            return Err(format!("GGPK 目标 {} 不是 FILE 记录", k));
        }
        let hdr_len = 12 + 32 + (old.name_len as usize) * 4;
        let rec_len = (hdr_len + data.len()) as u32;
        let digest = Sha256::digest(data);
        let pos = wf.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;

        wf.write_all(&rec_len.to_le_bytes())
            .map_err(|e| e.to_string())?;
        wf.write_all(b"FILE").map_err(|e| e.to_string())?;
        wf.write_all(&old.name_len.to_le_bytes())
            .map_err(|e| e.to_string())?;
        wf.write_all(&digest).map_err(|e| e.to_string())?;
        wf.write_all(&old.name_bytes).map_err(|e| e.to_string())?;
        wf.write_all(data).map_err(|e| e.to_string())?;

        let (ref parent, sel_idx) = chain[chain.len() - 2];
        let ep = parent.ents_pos + 12 * sel_idx as u64 + 4;
        wf.seek(SeekFrom::Start(ep)).map_err(|e| e.to_string())?;
        wf.write_all(&pos.to_le_bytes())
            .map_err(|e| e.to_string())?;
        logger.log(format!(
            "wrote {} at {} size {}",
            k,
            pos,
            hdr_len + data.len()
        ));
    }
    wf.flush().map_err(|e| e.to_string())?;
    wf.sync_all().map_err(|e| e.to_string())?;
    drop(wf);

    let mut dirs: HashMap<u64, usize> = HashMap::new();
    for &(_, ref chain) in &chains {
        for (depth, (r, _)) in chain[..chain.len() - 1].iter().enumerate() {
            dirs.insert(r.offset, depth);
        }
    }
    let mut order: Vec<(u64, usize)> = dirs.into_iter().collect();
    order.sort_by(|a, b| b.1.cmp(&a.1));

    for (dir_off, _) in order {
        let mut rdr = GgpkReader::open(ggpk_path)?;
        let r = rdr.read_rec(dir_off)?;
        let mut hasher = Sha256::new();
        for &(_nh, co) in &r.ents {
            let child = rdr.read_rec(co)?;
            hasher.update(child.hash);
        }
        let nh = hasher.finalize();
        drop(rdr);

        let mut wf2 = OpenOptions::new()
            .read(true)
            .write(true)
            .open(ggpk_path)
            .map_err(|e| e.to_string())?;
        wf2.seek(SeekFrom::Start(r.hash_pos))
            .map_err(|e| e.to_string())?;
        wf2.write_all(&nh).map_err(|e| e.to_string())?;
        wf2.sync_all().map_err(|e| e.to_string())?;
        let label = if r.name.is_empty() {
            "<root>".to_string()
        } else {
            r.name
        };
        logger.log(format!("rehashed dir {}", label));
    }
    if let Ok(m) = fs::metadata(ggpk_path) {
        logger.log(format!("done; ggpk size after: {}", m.len()));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn verify_patched_output(
    cfg: &PatchJobConfig,
    tw_tables: &[(String, String)],
    old_hdr: &IndexHeader,
    _patched_idx: &[u8],
    old_extracted: &HashMap<String, Vec<u8>>,
    host_name: &str,
    conv: Option<&OpenCcT2S>,
    opts: &PatchOpts,
    logger: &mut PatchLogger<'_>,
) -> Result<(), String> {
    let mut new_arc = if cfg.steam_mode {
        Archive::open(&cfg.game_dir, Some(&cfg.target))?
    } else {
        Archive::open(&cfg.target, None)?
    };
    let mut old_arc = if cfg.steam_mode {
        Archive::open(&cfg.game_dir, cfg.source_overlay.as_deref())?
    } else {
        let bak = cfg.game_dir.join("Content.ggpk.official");
        Archive::open(&bak, None)?
    };

    let new_idx = decompress_bundle(&new_arc.read_file("Bundles2/_.index.bin")?)?;
    let old_idx = decompress_bundle(&old_arc.read_file("Bundles2/_.index.bin")?)?;
    let new_hdr = parse_index_header(&new_idx)?;
    let orig_old_hdr = parse_index_header(&old_idx)?;

    let mut all_ok = true;
    let mut check = |cond: bool, msg: &str, l: &mut PatchLogger<'_>| {
        l.plain(format!("{} {}", if cond { "PASS" } else { "FAIL" }, msg));
        if !cond {
            all_ok = false;
        }
    };

    let paths_same = new_idx[new_hdr.reps_start..] == old_idx[orig_old_hdr.reps_start..];
    check(
        paths_same,
        &format!(
            "path directory byte-identical ({} files)",
            new_hdr.files_count
        ),
        logger,
    );
    check(
        new_hdr.files_count == old_hdr.files_count,
        &format!("file count identical ({})", new_hdr.files_count),
        logger,
    );

    let mut req_new = Vec::with_capacity(tw_tables.len() * 2 + 2);
    for (twp, enp) in tw_tables {
        req_new.push(twp.clone());
        req_new.push(enp.clone());
    }
    req_new.push("metadata/ui/uisettings.xml".to_string());
    req_new.push("data/statdescriptions/gem_stat_descriptions.csd".to_string());
    let mut want_new = HashSet::with_capacity(req_new.len());
    for p in &req_new {
        want_new.insert(hash_path(p));
    }
    let new_file_map = lookup_files(&new_idx, &new_hdr, &want_new);
    let new_ext = extract_many(&mut new_arc, &new_hdr, &new_file_map, &req_new)?;

    let mut bad_tables = 0usize;
    let mut bad_tw = 0usize;
    let mut bad_ptr = 0usize;
    let mut mq_ok = true;
    let mut mq_counts: Vec<(String, usize)> = Vec::new();
    let mut skipped_lag = 0usize;

    for (twp, enp) in tw_tables {
        let is_datcl = twp.to_ascii_lowercase().ends_with(".datcl64");
        let Some(orig_tw) = old_extracted.get(twp) else {
            continue;
        };
        if let Some(orig_en) = old_extracted.get(enp) {
            let ra = u32::from_le_bytes([orig_en[0], orig_en[1], orig_en[2], orig_en[3]]) as usize;
            let rb = u32::from_le_bytes([orig_tw[0], orig_tw[1], orig_tw[2], orig_tw[3]]) as usize;
            let ma = orig_en.windows(8).position(|w| w == [0xBB; 8]).unwrap_or(0);
            let mb = orig_tw.windows(8).position(|w| w == [0xBB; 8]).unwrap_or(0);
            if ra != rb || (ma.saturating_sub(4) / ra.max(1)) != (mb.saturating_sub(4) / rb.max(1))
            {
                skipped_lag += 1;
                continue;
            }
        } else {
            continue;
        }
        if new_ext.get(twp) != Some(orig_tw) {
            bad_tw += 1;
        }
        let Some(c) = new_ext.get(enp) else {
            bad_tables += 1;
            continue;
        };
        let expected = if let Some(cv) = conv {
            convert_dat_sc(cv, orig_tw, is_datcl)?.0
        } else {
            orig_tw.clone()
        };

        let low_en = enp.to_ascii_lowercase();
        if cfg.sc_mode
            && opts.mark_main_quests
            && (low_en == "data/balance/quest.datc64" || low_en == "data/balance/quest.datcl64")
        {
            let mi = expected
                .windows(8)
                .position(|w| w == [0xBB; 8])
                .unwrap_or(0);
            if c.len() < expected.len() || c[mi + 8..expected.len()] != expected[mi + 8..] {
                mq_ok = false;
                bad_tables += 1;
                continue;
            }
            let (exp_marked, mq_cnt) = mark_main_quests(&expected, is_datcl, "★★");
            if *c != exp_marked {
                mq_ok = false;
                bad_tables += 1;
            } else {
                let short = enp.rsplit('/').next().unwrap_or(enp).to_string();
                mq_counts.push((short, mq_cnt));
            }
            continue;
        }

        // Pointer safety verification against orig_tw (in SC mode)
        if cfg.sc_mode && orig_tw != c && orig_tw.len() == c.len() {
            if let Some(mi) = orig_tw.windows(8).position(|w| w == [0xBB; 8]) {
                let vstart = mi + 8;
                let mut k = vstart;
                while k + 2 <= orig_tw.len() {
                    if orig_tw[k..k + 2] != c[k..k + 2] {
                        if is_datcl {
                            if (k - vstart) % 4 != 0 {
                                bad_ptr += 1;
                            } else {
                                let prev_z =
                                    k < vstart + 4 || &orig_tw[k - 4..k] == b"\x00\x00\x00\x00";
                                let next_z = k + 8 > orig_tw.len()
                                    || &orig_tw[k + 4..k + 8] == b"\x00\x00\x00\x00";
                                if prev_z && next_z {
                                    bad_ptr += 1;
                                }
                            }
                        } else {
                            let prev_z = k < vstart + 2 || &orig_tw[k - 2..k] == b"\x00\x00";
                            if prev_z
                                && ((k + 8 <= orig_tw.len() && &orig_tw[k + 2..k + 8] == &[0u8; 6])
                                    || (k + 8 <= orig_tw.len()
                                        && &orig_tw[k + 3..k + 8] == &[0u8; 5]))
                            {
                                bad_ptr += 1;
                            }
                        }
                    }
                    k += 2;
                }
            }
        }

        if expected != *c {
            if expected.len() != c.len() {
                bad_tables += 1;
                continue;
            }
            let fixed_exp = fix_dat(&expected, is_datcl, None)?.0;
            if fixed_exp != *c {
                bad_tables += 1;
            }
        }
    }

    let label = if cfg.sc_mode {
        "simplified chinese (OpenCC T2S)"
    } else {
        "traditional chinese"
    };
    check(
        bad_tables == 0,
        &format!(
            "all {} english tables hold the {} tables ({} skipped schema diff)",
            tw_tables.len() - skipped_lag,
            label,
            skipped_lag
        ),
        logger,
    );
    if cfg.sc_mode {
        check(
            bad_ptr == 0,
            &format!(
                "0 corrupted uint64/uint32 pointers across all tables (bad={})",
                bad_ptr
            ),
            logger,
        );
        if opts.mark_main_quests {
            let desc = mq_counts
                .iter()
                .map(|(k, n)| format!("{}={}", k, n))
                .collect::<Vec<_>>()
                .join(", ");
            check(
                mq_ok && !mq_counts.is_empty() && mq_counts.iter().all(|(_, n)| *n > 0),
                &format!("main quests marked with ★★ ({})", desc),
                logger,
            );
        }
    }
    check(
        bad_tw == 0,
        "traditional chinese tables themselves unchanged",
        logger,
    );

    // Check uisettings.xml
    let ui_txt = new_ext
        .get("metadata/ui/uisettings.xml")
        .map(|b| decode_utf16le(b))
        .unwrap_or_default();
    if cfg.sc_mode {
        let expect_ttf = if opts.font_bold {
            "NotoSansSC-SemiBold.ttf"
        } else {
            "NotoSansSC-Regular.ttf"
        };
        let sc_cnt = ui_txt.matches(r#"typeface="Noto Sans SC""#).count();
        check(
            ui_txt.starts_with("\u{FEFF}<?xml")
                && ui_txt.contains(r#"id="NotoSansSC""#)
                && (ui_txt.contains(expect_ttf) || ui_txt.contains("NotoSansSC-Regular.ttf"))
                && sc_cnt >= 26,
            &format!("uisettings.xml valid header, Noto Sans SC refs: {}", sc_cnt),
            logger,
        );
        check(
            ui_txt.contains(r#"id="NotoSansCJKTC""#)
                && ui_txt.contains("Noto Sans SC,Noto Sans CJK TC"),
            "uisettings.xml keeps Noto Sans CJK TC as fallback",
            logger,
        );
    } else {
        let tc_cnt = ui_txt.matches("Noto Sans CJK TC").count();
        check(
            ui_txt.starts_with("\u{FEFF}<?xml") && tc_cnt >= 26,
            &format!("uisettings.xml valid header, CJK TC font refs: {}", tc_cnt),
            logger,
        );
    }
    let probs = validate_uisettings(&ui_txt);
    check(
        probs.is_empty(),
        "uisettings.xml passes the game's font-inheritance rule",
        logger,
    );

    // Check .csd
    if let Some(csd_new) = new_ext.get("data/statdescriptions/gem_stat_descriptions.csd") {
        let t = decode_utf16le(csd_new);
        let first_desc = t
            .find("description\r\n")
            .map(|i| &t[i..(i + 400).min(t.len())])
            .unwrap_or("");
        let pre_lang = first_desc.split("\tlang \"").next().unwrap_or("");
        check(
            pre_lang.chars().any(is_cjk),
            "csd default text is now Chinese",
            logger,
        );
    }

    // Random sample of untouched bundles byte-identical
    let host_rel = format!("Bundles2/{}.bundle.bin", host_name);
    let mut by_bundle: BTreeMap<u32, Vec<FileEntry>> = BTreeMap::new();
    let nf = orig_old_hdr.files_count;
    let step = (nf / 2000).max(1);
    for idx_i in (0..nf).step_by(step) {
        let Some(ent) = entry_at(&old_idx, &orig_old_hdr, idx_i) else {
            continue;
        };
        let bname = &orig_old_hdr.bundles[ent.bundle_index as usize].name;
        let rel = format!("Bundles2/{}.bundle.bin", bname);
        if rel == host_rel || !old_arc.find_exists(&rel) {
            continue;
        }
        by_bundle.entry(ent.bundle_index).or_default().push(ent);
    }
    let mut chosen: Vec<(u32, Vec<FileEntry>)> = by_bundle.into_iter().collect();
    chosen.sort_by(|a, b| b.1.len().cmp(&a.1.len()));
    chosen.truncate(12);
    let mut compared = 0usize;
    let mut diffs = 0usize;
    for (bi, ents) in chosen {
        let rel = format!(
            "Bundles2/{}.bundle.bin",
            orig_old_hdr.bundles[bi as usize].name
        );
        let ob = decompress_bundle(&old_arc.read_file(&rel)?)?;
        let nb = decompress_bundle(&new_arc.read_file(&rel)?)?;
        for e in ents.iter().take(64) {
            let off = e.offset as usize;
            let sz = e.size as usize;
            if off + sz <= ob.len() && off + sz <= nb.len() {
                if ob[off..off + sz] != nb[off..off + sz] {
                    diffs += 1;
                }
                compared += 1;
            }
        }
    }
    check(
        diffs == 0 && compared >= 10,
        &format!(
            "{} random untouched slices byte-identical to backup",
            compared
        ),
        logger,
    );

    if cfg.steam_mode {
        for rel in [host_rel, "Bundles2/_.index.bin".to_string()] {
            let fp = cfg.target.join(&rel);
            let exists = fp.is_file();
            check(exists, &format!("{} exists in staging", rel), logger);
            if exists {
                let raw = fs::read(&fp).map_err(|e| e.to_string())?;
                let dec = decompress_bundle(&raw)?;
                check(
                    !dec.is_empty(),
                    &format!(
                        "{} decompresses cleanly ({:.1} MB -> {:.1} MB)",
                        rel,
                        raw.len() as f64 / 1e6,
                        dec.len() as f64 / 1e6
                    ),
                    logger,
                );
            }
        }
    }

    logger.plain(format!("OVERALL: {}", if all_ok { "PASS" } else { "FAIL" }));
    if !all_ok {
        return Err("核对没通过，已放弃本次补丁".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fix_text_swaps_punctuation_and_balances_pairs() {
        assert_eq!(fix_text("ABC：值（100）").0, "ABC:值(100)");
        // Does not touch pure Chinese without preceding ASCII
        assert_eq!(fix_text("中文：正常").1, 0);
        // Skips markup tags so ASCII inside tags doesn't swap outside unless closing tag preceded by ASCII?
        // Note `shown_prev` skips `<tag>` and checks char before `<`
        assert_eq!(fix_text("你好<tag>：测试").0, "你好<tag>：测试");
        assert_eq!(fix_text("A<tag>：测试").0, "A<tag>:测试");
    }

    #[test]
    fn mark_main_quests_appends_stars_on_type_zero_only() {
        let mut dat = Vec::new();
        dat.extend_from_slice(&2u32.to_le_bytes()); // rows = 2
                                                    // Row width 40 bytes each; row 0 type=0 (main), row 1 type=1 (side)
        let mut row0 = vec![0u8; 40];
        row0[0..8].copy_from_slice(&8u64.to_le_bytes()); // id ptr -> "Q1"
        row0[12..20].copy_from_slice(&16u64.to_le_bytes()); // name ptr -> "主线"
        row0[33] = 0;
        let mut row1 = vec![0u8; 40];
        row1[0..8].copy_from_slice(&8u64.to_le_bytes());
        row1[12..20].copy_from_slice(&24u64.to_le_bytes()); // name ptr -> "支线"
        row1[33] = 1;
        dat.extend_from_slice(&row0);
        dat.extend_from_slice(&row1);
        dat.extend_from_slice(&[0xBB; 8]);
        // var offsets relative to +8: off 0..8 -> "Q1\0\0", off 8..16 -> "主线\0\0", off 16..24 -> "支线\0\0"
        dat.extend_from_slice(&encode_utf16le("Q1\0\0")); // 8 bytes (ptr 8)
        dat.extend_from_slice(&encode_utf16le("主线\0\0")); // 8 bytes (ptr 16)
        dat.extend_from_slice(&encode_utf16le("支线\0\0")); // 8 bytes (ptr 24)

        let (out, cnt) = mark_main_quests(&dat, false, "★★");
        assert_eq!(cnt, 1);
        let text = decode_utf16le(&out[out.windows(8).position(|w| w == [0xBB; 8]).unwrap() + 8..]);
        assert!(text.contains("★★主线"));
        assert!(!text.contains("★★支线"));
    }

    #[test]
    #[ignore]
    fn readonly_live_steam_patch_verify_dryrun() {
        let g = Path::new("/Volumes/XNJ/SteamLibrary/steamapps/common/Path of Exile 2");
        if !g.join("Bundles2/_.index.bin").is_file() {
            return;
        }
        let target = g.join(".poe2zh.dryrun.patchtest");
        let log_file = std::env::temp_dir().join("poe2zh_dryrun.log");
        let _ = fs::remove_dir_all(&target);
        let _ = fs::remove_file(&log_file);
        let cfg = PatchJobConfig {
            steam_mode: true,
            game_dir: g.to_path_buf(),
            target: target.clone(),
            source_overlay: None,
            sc_mode: true,
            opts: PatchOpts::default(),
        };
        let cancel = AtomicBool::new(false);
        let res = run_patch_and_verify(&cfg, &log_file, &|s| eprintln!("  {}", s), &cancel);
        let log_txt = fs::read_to_string(&log_file).unwrap_or_default();
        let _ = fs::remove_dir_all(&target);
        let _ = fs::remove_file(&log_file);
        assert!(res.is_ok(), "dryrun failed: {:?}\n{}", res, log_txt);
        assert!(
            log_txt.contains("OVERALL: PASS"),
            "missing OVERALL: PASS:\n{}",
            log_txt
        );
    }
}
