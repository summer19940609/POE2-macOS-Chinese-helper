use crate::backend::{game_mode, MSG_PERM};
use crate::ooz::decompress_bundle;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const DEFAULT_MURMUR_SEED: u64 = 0x1337_B33F;

pub fn murmur64a(data: &[u8], seed: u64) -> u64 {
    const M: u64 = 0xC6A4_A793_5BD1_E995;
    const R: u32 = 47;
    let mut h = seed ^ ((data.len() as u64).wrapping_mul(M));
    let n = data.len() / 8;
    for i in 0..n {
        let b = &data[i * 8..i * 8 + 8];
        let mut k = u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
        k = k.wrapping_mul(M);
        k ^= k >> R;
        k = k.wrapping_mul(M);
        h ^= k;
        h = h.wrapping_mul(M);
    }
    let tail = &data[n * 8..];
    if !tail.is_empty() {
        let mut buf = [0u8; 8];
        buf[..tail.len()].copy_from_slice(tail);
        h ^= u64::from_le_bytes(buf);
        h = h.wrapping_mul(M);
    }
    h ^= h >> R;
    h = h.wrapping_mul(M);
    h ^= h >> R;
    h
}

#[inline]
pub fn hash_path(path: &str) -> u64 {
    murmur64a(path.to_ascii_lowercase().as_bytes(), DEFAULT_MURMUR_SEED)
}

#[derive(Debug, Clone)]
pub struct BundleMeta {
    pub name: String,
    pub uncompressed_size: u32,
    pub size_field_offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileEntry {
    pub hash: u64,
    pub bundle_index: u32,
    pub offset: u32,
    pub size: u32,
    pub entry_offset: usize,
}

pub struct GgpkRec {
    pub offset: u64,
    pub tag: [u8; 4],
    pub name_len: u32,
    pub hash_pos: u64,
    pub hash: [u8; 32],
    pub name_bytes: Vec<u8>,
    pub name: String,
    pub ents_pos: u64,
    pub ents: Vec<(i32, u64)>,
    pub data_off: u64,
    pub data_size: u64,
}

pub struct GgpkReader {
    file: File,
    pub root: u64,
}

impl GgpkReader {
    pub fn open(path: &Path) -> Result<Self, String> {
        let mut file = File::open(path).map_err(|e| format!("打开 GGPK 失败：{}", e))?;
        let mut h = [0u8; 28];
        file.read_exact(&mut h)
            .map_err(|e| format!("读取 GGPK 文件头失败：{}", e))?;
        let ver = u32::from_le_bytes([h[8], h[9], h[10], h[11]]);
        if &h[4..8] != b"GGPK" || ver != 4 {
            return Err("不支持的 Content.ggpk 格式".to_string());
        }
        let root = u64::from_le_bytes([h[12], h[13], h[14], h[15], h[16], h[17], h[18], h[19]]);
        Ok(Self { file, root })
    }

    pub fn read_rec(&mut self, offset: u64) -> Result<GgpkRec, String> {
        self.file
            .seek(SeekFrom::Start(offset))
            .map_err(|e| e.to_string())?;
        let mut hdr = [0u8; 12];
        self.file.read_exact(&mut hdr).map_err(|e| e.to_string())?;
        let len = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let tag = [hdr[4], hdr[5], hdr[6], hdr[7]];
        let nl = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]);
        let cnt = if &tag == b"PDIR" {
            let mut b = [0u8; 4];
            self.file.read_exact(&mut b).map_err(|e| e.to_string())?;
            u32::from_le_bytes(b)
        } else {
            0
        };
        let hash_pos = self.file.stream_position().map_err(|e| e.to_string())?;
        let mut hash = [0u8; 32];
        self.file.read_exact(&mut hash).map_err(|e| e.to_string())?;

        let mut name_bytes = vec![0u8; (nl as usize) * 4];
        self.file
            .read_exact(&mut name_bytes)
            .map_err(|e| e.to_string())?;
        let name = decode_utf32le_z(&name_bytes);

        let mut ents_pos = 0;
        let mut ents = Vec::new();
        let mut data_off = 0;
        let mut data_size = 0;
        if &tag == b"PDIR" {
            ents_pos = self.file.stream_position().map_err(|e| e.to_string())?;
            let mut eb = vec![0u8; (cnt as usize) * 12];
            self.file.read_exact(&mut eb).map_err(|e| e.to_string())?;
            ents.reserve(cnt as usize);
            for chunk in eb.chunks_exact(12) {
                let nh = i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                let co = u64::from_le_bytes([
                    chunk[4], chunk[5], chunk[6], chunk[7], chunk[8], chunk[9], chunk[10],
                    chunk[11],
                ]);
                ents.push((nh, co));
            }
        } else {
            data_off = self.file.stream_position().map_err(|e| e.to_string())?;
            data_size = (offset + len as u64).saturating_sub(data_off);
        }

        Ok(GgpkRec {
            offset,
            tag,
            name_len: nl,
            hash_pos,
            hash,
            name_bytes,
            name,
            ents_pos,
            ents,
            data_off,
            data_size,
        })
    }

    pub fn chain(&mut self, rel_path: &str) -> Result<Vec<(GgpkRec, usize)>, String> {
        let mut out = Vec::new();
        let mut cur = self.root;
        for part in rel_path.split('/') {
            let rec = self.read_rec(cur)?;
            let mut hit = None;
            for (ei, &(_nh, co)) in rec.ents.iter().enumerate() {
                let child = self.read_rec(co)?;
                if child.name.eq_ignore_ascii_case(part) {
                    hit = Some((ei, co));
                    break;
                }
            }
            let (sel_idx, next_off) = hit.ok_or_else(|| format!("GGPK 找不到路径段 {}", part))?;
            out.push((rec, sel_idx));
            cur = next_off;
        }
        let leaf = self.read_rec(cur)?;
        out.push((leaf, 0));
        Ok(out)
    }

    pub fn find(&mut self, rel_path: &str) -> Result<Option<GgpkRec>, String> {
        let mut cur = self.root;
        for part in rel_path.split('/') {
            let rec = self.read_rec(cur)?;
            let mut hit = None;
            for &(_nh, co) in &rec.ents {
                let child = self.read_rec(co)?;
                if child.name.eq_ignore_ascii_case(part) {
                    hit = Some(co);
                    break;
                }
            }
            let Some(next) = hit else { return Ok(None) };
            cur = next;
        }
        self.read_rec(cur).map(Some)
    }

    pub fn read_file(&mut self, rel_path: &str) -> Result<Vec<u8>, String> {
        let rec = self
            .find(rel_path)?
            .ok_or_else(|| format!("GGPK 中找不到文件：{}", rel_path))?;
        self.file
            .seek(SeekFrom::Start(rec.data_off))
            .map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; rec.data_size as usize];
        self.file.read_exact(&mut buf).map_err(|e| e.to_string())?;
        Ok(buf)
    }
}

pub fn decode_utf32le_z(bytes: &[u8]) -> String {
    let mut s = String::new();
    for ch in bytes.chunks_exact(4) {
        let cp = u32::from_le_bytes([ch[0], ch[1], ch[2], ch[3]]);
        if cp == 0 {
            break;
        }
        if let Some(c) = char::from_u32(cp) {
            s.push(c);
        }
    }
    s
}

pub struct LooseFs {
    pub root: PathBuf,
    pub overlay: Option<PathBuf>,
}

impl LooseFs {
    pub fn new(root: &Path, overlay: Option<&Path>) -> Self {
        Self {
            root: fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf()),
            overlay: overlay.map(|o| fs::canonicalize(o).unwrap_or_else(|_| o.to_path_buf())),
        }
    }

    fn resolve_in(base: &Path, rel: &str) -> Option<PathBuf> {
        let direct = rel
            .split('/')
            .fold(base.to_path_buf(), |p, part| p.join(part));
        if direct.is_file() {
            return Some(direct);
        }
        let mut cur = base.to_path_buf();
        for part in rel.split('/') {
            if !cur.is_dir() {
                return None;
            }
            let Ok(ents) = fs::read_dir(&cur) else {
                return None;
            };
            let mut hit = None;
            for ent in ents.flatten() {
                if ent.file_name().to_string_lossy().eq_ignore_ascii_case(part) {
                    hit = Some(ent.path());
                    break;
                }
            }
            cur = hit?;
        }
        cur.is_file().then_some(cur)
    }

    pub fn resolve(&self, rel: &str) -> Option<PathBuf> {
        if let Some(ref ov) = self.overlay {
            if let Some(p) = Self::resolve_in(ov, rel) {
                return Some(p);
            }
            if rel.len() > 9 && rel[..9].eq_ignore_ascii_case("bundles2/") {
                if let Some(p) = Self::resolve_in(ov, &rel[9..]) {
                    return Some(p);
                }
            }
        }
        Self::resolve_in(&self.root, rel)
    }

    pub fn exists(&self, rel: &str) -> bool {
        self.resolve(rel).is_some()
    }

    pub fn read_file(&self, rel: &str) -> Result<Vec<u8>, String> {
        let p = self
            .resolve(rel)
            .ok_or_else(|| format!("找不到资源文件：{}", rel))?;
        fs::read(&p).map_err(|e| {
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                MSG_PERM.to_string()
            } else {
                format!("读取 {} 失败：{}", rel, e)
            }
        })
    }
}

pub enum Archive {
    Loose(LooseFs),
    Ggpk(GgpkReader),
}

impl Archive {
    pub fn open(target: &Path, overlay: Option<&Path>) -> Result<Self, String> {
        if target.is_dir() {
            Ok(Self::Loose(LooseFs::new(target, overlay)))
        } else {
            Ok(Self::Ggpk(GgpkReader::open(target)?))
        }
    }

    pub fn find_exists(&mut self, rel: &str) -> bool {
        match self {
            Self::Loose(fs) => fs.exists(rel),
            Self::Ggpk(g) => g.find(rel).ok().flatten().is_some(),
        }
    }

    pub fn read_file(&mut self, rel: &str) -> Result<Vec<u8>, String> {
        match self {
            Self::Loose(fs) => fs.read_file(rel),
            Self::Ggpk(g) => g.read_file(rel),
        }
    }
}

#[inline]
fn u32_le(b: &[u8], off: usize) -> Result<u32, String> {
    if off + 4 > b.len() {
        return Err("index 索引越界".to_string());
    }
    Ok(u32::from_le_bytes([
        b[off],
        b[off + 1],
        b[off + 2],
        b[off + 3],
    ]))
}

pub struct IndexHeader {
    pub bundles: Vec<BundleMeta>,
    pub files_start: usize,
    pub files_count: usize,
    pub reps_start: usize,
}

pub fn parse_index_header(idx: &[u8]) -> Result<IndexHeader, String> {
    let nb = u32_le(idx, 0)? as usize;
    let mut p = 4usize;
    let mut bundles = Vec::with_capacity(nb);
    for _ in 0..nb {
        let nl = u32_le(idx, p)? as usize;
        p += 4;
        if p + nl + 4 > idx.len() {
            return Err("index bundle 目录格式损坏".to_string());
        }
        let name = String::from_utf8_lossy(&idx[p..p + nl]).into_owned();
        p += nl;
        let uncompressed_size = u32_le(idx, p)?;
        bundles.push(BundleMeta {
            name,
            uncompressed_size,
            size_field_offset: p,
        });
        p += 4;
    }
    let files_count = u32_le(idx, p)? as usize;
    p += 4;
    let files_start = p;
    let files_end = files_start
        .checked_add(files_count.saturating_mul(20))
        .ok_or("index file count overflow")?;
    if files_end > idx.len() {
        return Err("index 文件表截断".to_string());
    }
    Ok(IndexHeader {
        bundles,
        files_start,
        files_count,
        reps_start: files_end,
    })
}

/// Linear 20-byte entry lookup directly inside decompressed `_.index.bin`,
/// avoiding building a 4.9M-entry HashMap (~15 ms in release).
pub fn lookup_files(
    idx: &[u8],
    hdr: &IndexHeader,
    wanted: &HashSet<u64>,
) -> HashMap<u64, FileEntry> {
    let mut out = HashMap::with_capacity(wanted.len());
    if wanted.is_empty() {
        return out;
    }
    let fstart = hdr.files_start;
    let fend = fstart + hdr.files_count * 20;
    let table = &idx[fstart..fend];
    for (i, rec) in table.chunks_exact(20).enumerate() {
        let h = u64::from_le_bytes([
            rec[0], rec[1], rec[2], rec[3], rec[4], rec[5], rec[6], rec[7],
        ]);
        if wanted.contains(&h) {
            out.insert(
                h,
                FileEntry {
                    hash: h,
                    bundle_index: u32::from_le_bytes([rec[8], rec[9], rec[10], rec[11]]),
                    offset: u32::from_le_bytes([rec[12], rec[13], rec[14], rec[15]]),
                    size: u32::from_le_bytes([rec[16], rec[17], rec[18], rec[19]]),
                    entry_offset: fstart + i * 20,
                },
            );
            if out.len() == wanted.len() {
                break;
            }
        }
    }
    out
}

pub fn entry_at(idx: &[u8], hdr: &IndexHeader, index: usize) -> Option<FileEntry> {
    if index >= hdr.files_count {
        return None;
    }
    let off = hdr.files_start + index * 20;
    let rec = &idx[off..off + 20];
    Some(FileEntry {
        hash: u64::from_le_bytes([
            rec[0], rec[1], rec[2], rec[3], rec[4], rec[5], rec[6], rec[7],
        ]),
        bundle_index: u32::from_le_bytes([rec[8], rec[9], rec[10], rec[11]]),
        offset: u32::from_le_bytes([rec[12], rec[13], rec[14], rec[15]]),
        size: u32::from_le_bytes([rec[16], rec[17], rec[18], rec[19]]),
        entry_offset: off,
    })
}

fn contains_ascii_ignore_case(hay: &[u8], needle_lower: &[u8]) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if hay.len() < needle_lower.len() {
        return false;
    }
    let first = needle_lower[0];
    let limit = hay.len() - needle_lower.len() + 1;
    for i in 0..limit {
        if hay[i].to_ascii_lowercase() == first {
            let mut m = true;
            for j in 1..needle_lower.len() {
                if hay[i + j].to_ascii_lowercase() != needle_lower[j] {
                    m = false;
                    break;
                }
            }
            if m {
                return true;
            }
        }
    }
    false
}

/// Decodes path directory segments from `_.index.bin`.
/// If `need_substrs` is `Some`, skips segments not containing any lowercase ASCII substring.
pub fn scan_index_paths(
    idx: &[u8],
    hdr: &IndexHeader,
    need_substrs: Option<&[&[u8]]>,
) -> Result<Vec<String>, String> {
    let nr = u32_le(idx, hdr.reps_start)? as usize;
    let rp = hdr.reps_start + 4;
    let rend = rp
        .checked_add(nr.saturating_mul(20))
        .ok_or("index reps count overflow")?;
    if rend > idx.len() {
        return Err("index reps 表截断".to_string());
    }
    let rep_data = decompress_bundle(&idx[rend..])?;
    let mut paths = Vec::new();

    for rec in idx[rp..rend].chunks_exact(20) {
        let off = u32::from_le_bytes([rec[8], rec[9], rec[10], rec[11]]) as usize;
        let sz = u32::from_le_bytes([rec[12], rec[13], rec[14], rec[15]]) as usize;
        if off + sz > rep_data.len() {
            return Err("index path rep 越界".to_string());
        }
        let seg = &rep_data[off..off + sz];
        if let Some(subs) = need_substrs {
            if !subs.iter().any(|k| contains_ascii_ignore_case(seg, k)) {
                continue;
            }
        }
        let mut q = 0usize;
        let mut base = false;
        let mut temp: Vec<String> = Vec::new();
        while q + 4 <= seg.len() {
            let cmd = u32::from_le_bytes([seg[q], seg[q + 1], seg[q + 2], seg[q + 3]]);
            q += 4;
            if cmd == 0 {
                base = !base;
                if base {
                    temp.clear();
                }
                continue;
            }
            let Some(nul_rel) = seg[q..].iter().position(|&b| b == 0) else {
                break;
            };
            let raw_s = String::from_utf8_lossy(&seg[q..q + nul_rel]).into_owned();
            q += nul_rel + 1;
            let full = if (cmd as usize) >= 1 && (cmd as usize) - 1 < temp.len() {
                format!("{}{}", temp[(cmd as usize) - 1], raw_s)
            } else {
                raw_s
            };
            if base {
                temp.push(full);
            } else {
                paths.push(full);
            }
        }
    }
    Ok(paths)
}

/// Sequentially reads required bundles from disk (avoiding USB exFAT seek thrash),
/// then decompresses and slices ONLY the requested entries in parallel across CPU threads.
pub fn extract_many(
    arc: &mut Archive,
    hdr: &IndexHeader,
    files: &HashMap<u64, FileEntry>,
    req_paths: &[String],
) -> Result<HashMap<String, Vec<u8>>, String> {
    let mut by_bundle: HashMap<usize, Vec<(String, usize, usize)>> = HashMap::new();
    let mut seen = HashSet::new();
    for p in req_paths {
        if !seen.insert(p) {
            continue;
        }
        let h = hash_path(p);
        let Some(ent) = files.get(&h) else {
            continue;
        };
        let bi = ent.bundle_index as usize;
        if bi >= hdr.bundles.len() {
            continue;
        }
        by_bundle
            .entry(bi)
            .or_default()
            .push((p.clone(), ent.offset as usize, ent.size as usize));
    }

    let mut bis: Vec<usize> = by_bundle.keys().copied().collect();
    bis.sort_unstable();

    let mut jobs: Vec<(Vec<u8>, Vec<(String, usize, usize)>)> = Vec::new();
    for bi in bis {
        let rel = format!("Bundles2/{}.bundle.bin", hdr.bundles[bi].name);
        if !arc.find_exists(&rel) {
            continue;
        }
        let raw = arc.read_file(&rel)?;
        if let Some(items) = by_bundle.remove(&bi) {
            jobs.push((raw, items));
        }
    }

    if jobs.is_empty() {
        return Ok(HashMap::new());
    }

    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 6))
        .unwrap_or(4)
        .min(jobs.len());
    let next_job = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<Result<Vec<(String, Vec<u8>)>, String>> = std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(workers);
        let jobs_ref = &jobs;
        let next_ref = &next_job;
        for _ in 0..workers {
            handles.push(s.spawn(move || {
                let mut local = Vec::new();
                loop {
                    let ji = next_ref.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if ji >= jobs_ref.len() {
                        break;
                    }
                    let (raw, items) = &jobs_ref[ji];
                    let res = decompress_bundle(raw).and_then(|buf| {
                        let mut slices = Vec::with_capacity(items.len());
                        for (p, off, sz) in items {
                            let (off, sz) = (*off, *sz);
                            if off + sz > buf.len() {
                                return Err(format!("文件切片越界：{}", p));
                            }
                            slices.push((p.clone(), buf[off..off + sz].to_vec()));
                        }
                        Ok(slices)
                    });
                    local.push(res);
                }
                local
            }));
        }
        let mut all = Vec::new();
        for h in handles {
            all.extend(h.join().unwrap_or_default());
        }
        all
    });

    let mut out = HashMap::with_capacity(seen.len());
    for batch in results {
        for (p, data) in batch? {
            out.insert(p, data);
        }
    }
    Ok(out)
}

pub fn decode_utf16le(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

pub fn encode_utf16le(s: &str) -> Vec<u8> {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut out = Vec::with_capacity(units.len() * 2);
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

pub fn has_cjk_run_2(s: &str) -> bool {
    let mut streak = 0usize;
    for ch in s.chars() {
        if ('\u{4e00}'..='\u{9fff}').contains(&ch) {
            streak += 1;
            if streak >= 2 {
                return true;
            }
        } else {
            streak = 0;
        }
    }
    false
}

/// Fast native language state reader replacing `tools/state.py`.
/// Reads `data/balance/baseitemtypes.datc64` and `metadata/ui/uisettings.xml` only.
pub fn read_state_native(dir: &Path) -> (String, String) {
    let mode = game_mode(dir);
    let (check_file, target): (PathBuf, &Path) = match mode {
        "standalone" => {
            let ggpk = dir.join("Content.ggpk");
            (ggpk.clone(), dir)
        }
        "steam" => (dir.join("Bundles2/_.index.bin"), dir),
        _ => return ("?".to_string(), "找不到有效的游戏文件".to_string()),
    };
    let archive_target = if mode == "standalone" {
        dir.join("Content.ggpk")
    } else {
        target.to_path_buf()
    };
    if let Err(e) = File::open(&check_file) {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            return ("?".to_string(), MSG_PERM.to_string());
        }
        return ("?".to_string(), format!("打不开游戏资源文件：{}", e));
    }

    let mut arc = match Archive::open(&archive_target, None) {
        Ok(a) => a,
        Err(e) => return ("?".to_string(), e),
    };
    let idx_raw = match arc.read_file("Bundles2/_.index.bin") {
        Ok(b) => b,
        Err(e) => return ("?".to_string(), e),
    };
    let idx = match decompress_bundle(&idx_raw) {
        Ok(b) => b,
        Err(e) => return ("?".to_string(), format!("解压索引失败：{}", e)),
    };
    let hdr = match parse_index_header(&idx) {
        Ok(h) => h,
        Err(e) => return ("?".to_string(), e),
    };

    let base_path = "data/balance/baseitemtypes.datc64".to_string();
    let ui_path = "metadata/ui/uisettings.xml".to_string();
    let wanted = HashSet::from([hash_path(&base_path), hash_path(&ui_path)]);
    let files = lookup_files(&idx, &hdr, &wanted);
    let extracted = match extract_many(
        &mut arc,
        &hdr,
        &files,
        &[base_path.clone(), ui_path.clone()],
    ) {
        Ok(m) => m,
        Err(e) => return ("?".to_string(), format!("读取游戏资源包失败：{}", e)),
    };

    let Some(base_bytes) = extracted.get(&base_path) else {
        return (
            "?".to_string(),
            "读取不到 data/balance/baseitemtypes.datc64".to_string(),
        );
    };
    let var_slice = base_bytes
        .windows(8)
        .position(|w| w == [0xbb; 8])
        .map(|pos| &base_bytes[pos + 8..])
        .unwrap_or(&[]);
    let var_text = decode_utf16le(var_slice);
    if !has_cjk_run_2(&var_text) {
        return ("EN".to_string(), String::new());
    }
    let ui_txt = extracted
        .get(&ui_path)
        .map(|b| decode_utf16le(b))
        .unwrap_or_default();
    if ui_txt.contains(r#"typeface="Noto Sans SC""#)
        && ui_txt.contains("<Font ")
        && ui_txt.contains(r#"id="NotoSansSC""#)
    {
        ("ZHS".to_string(), String::new())
    } else {
        ("ZH".to_string(), String::new())
    }
}

/// Convenience store for filter translation (`translate_filter`) matching `poeget.Store`.
pub struct BundleStore {
    arc: Archive,
    hdr: IndexHeader,
    cache: HashMap<u32, Vec<u8>>,
}

impl BundleStore {
    pub fn open_with_index(
        target: &Path,
        overlay: Option<&Path>,
    ) -> Result<(Self, Vec<u8>), String> {
        let mut arc = Archive::open(target, overlay)?;
        let idx_raw = arc.read_file("Bundles2/_.index.bin")?;
        let idx = decompress_bundle(&idx_raw)?;
        let hdr = parse_index_header(&idx)?;
        Ok((
            Self {
                arc,
                hdr,
                cache: HashMap::new(),
            },
            idx,
        ))
    }

    pub fn get_with_idx(&mut self, idx: &[u8], rel_path: &str) -> Result<Option<Vec<u8>>, String> {
        let h = hash_path(rel_path);
        let map = lookup_files(idx, &self.hdr, &HashSet::from([h]));
        let Some(ent) = map.get(&h) else {
            return Ok(None);
        };
        let bi = ent.bundle_index;
        if let Some(buf) = self.cache.get(&bi) {
            let off = ent.offset as usize;
            let sz = ent.size as usize;
            return Ok(buf.get(off..off + sz).map(|s| s.to_vec()));
        }
        let rel = format!("Bundles2/{}.bundle.bin", self.hdr.bundles[bi as usize].name);
        if !self.arc.find_exists(&rel) {
            return Ok(None);
        }
        let raw = self.arc.read_file(&rel)?;
        let buf = decompress_bundle(&raw)?;
        let off = ent.offset as usize;
        let sz = ent.size as usize;
        let slice = buf.get(off..off + sz).map(|s| s.to_vec());
        if self.cache.len() > 8 {
            self.cache.clear();
        }
        self.cache.insert(bi, buf);
        Ok(slice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn murmur64a_matches_python_reference() {
        // Exact constants from tools/poeget.py murmur64a()
        assert_eq!(murmur64a(b"", DEFAULT_MURMUR_SEED), 0xf42a_94e6_9cff_42fe);
        assert_eq!(
            hash_path("data/balance/baseitemtypes.datc64"),
            0xd5a0_434b_85f3_bd17
        );
        assert_eq!(
            hash_path("Data/Balance/BaseItemTypes.datc64"),
            hash_path("data/balance/baseitemtypes.datc64")
        );
    }

    #[test]
    #[ignore]
    fn readonly_live_game_state_parity() {
        let g = crate::backend::detect_game();
        if !crate::backend::valid_game(&g) {
            return;
        }
        let t0 = std::time::Instant::now();
        let (st, err) = read_state_native(&g);
        let dt = t0.elapsed();
        assert!(
            matches!(st.as_str(), "EN" | "ZH" | "ZHS"),
            "unexpected state={} err={}",
            st,
            err
        );
        eprintln!(
            "readonly_live_game_state_parity: {} -> {} ({:.1} ms)",
            g.display(),
            st,
            dt.as_secs_f64() * 1000.0
        );
    }

    #[test]
    fn scan_index_paths_decodes_prefix_compression() {
        // Build a synthetic minimal _.index.bin in memory with 1 bundle, 1 file, 1 rep
        let mut idx = Vec::new();
        idx.extend_from_slice(&1u32.to_le_bytes()); // nb = 1
        let bname = b"Folders/data/1/test";
        idx.extend_from_slice(&(bname.len() as u32).to_le_bytes());
        idx.extend_from_slice(bname);
        idx.extend_from_slice(&100u32.to_le_bytes()); // uncompressed_size

        idx.extend_from_slice(&1u32.to_le_bytes()); // nf = 1
        idx.extend_from_slice(&hash_path("data/balance/quest.datc64").to_le_bytes());
        idx.extend_from_slice(&0u32.to_le_bytes()); // bi
        idx.extend_from_slice(&0u32.to_le_bytes()); // off
        idx.extend_from_slice(&50u32.to_le_bytes()); // sz

        // rep segment: base prefix "data/balance/" then emitted "quest.datc64"
        let mut seg = Vec::new();
        seg.extend_from_slice(&0u32.to_le_bytes()); // base = true
        seg.extend_from_slice(&1u32.to_le_bytes()); // cmd 1 (append new base)
        seg.extend_from_slice(b"data/balance/\0");
        seg.extend_from_slice(&0u32.to_le_bytes()); // base = false
        seg.extend_from_slice(&1u32.to_le_bytes()); // cmd 1 => temp[0] + "quest.datc64"
        seg.extend_from_slice(b"quest.datc64\0");

        let rep_bundle = crate::ooz::build_raw_bundle(&seg, 262_144);
        idx.extend_from_slice(&1u32.to_le_bytes()); // nr = 1
        idx.extend_from_slice(&0u64.to_le_bytes()); // h
        idx.extend_from_slice(&0u32.to_le_bytes()); // off
        idx.extend_from_slice(&(seg.len() as u32).to_le_bytes()); // sz
        idx.extend_from_slice(&(seg.len() as u32).to_le_bytes()); // rsz
        idx.extend_from_slice(&rep_bundle);

        let hdr = parse_index_header(&idx).unwrap();
        let all = scan_index_paths(&idx, &hdr, None).unwrap();
        assert_eq!(all, vec!["data/balance/quest.datc64"]);

        let filtered = scan_index_paths(&idx, &hdr, Some(&[b"quest"])).unwrap();
        assert_eq!(filtered, vec!["data/balance/quest.datc64"]);

        let missed = scan_index_paths(&idx, &hdr, Some(&[b"nonexistent"])).unwrap();
        assert!(missed.is_empty());
    }
}
