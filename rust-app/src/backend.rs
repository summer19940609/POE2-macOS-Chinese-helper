use crate::config::{
    home_dir, load_app_config, load_game_ver_cache, log_path, save_app_config, save_game_ver_cache,
    write_atomic, APP_VERSION,
};
use crate::ini::get_game_ini;
use crate::patcher::{run_patch_and_verify, PatchJobConfig};
use crate::poe_bundle::read_state_native;
use crate::updater::newer_than;
use chrono::{DateTime, Local, TimeZone, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::os::unix::io::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub const APP_EXE: &str = "Path of Exile 2.app/Contents/MacOS/Path of Exile 2";
pub const STEAM_EXE: &str = "PathOfExileClient.app/Contents/MacOS/Path of Exile 2";
pub const STEAM_APP_ID: &str = "2694490";
pub const STEAM_BACKUP_DIR: &str = ".poe2zh-official";
pub const STEAM_STAGE_DIR: &str = ".poe2zh.patchtest";
const PATCH_SERVER: &str = "patch.pathofexile2.com:13060";

pub const MSG_PERM: &str = "没有权限读取游戏文件。如果游戏装在外置硬盘：系统设置 → 隐私与安全性 → 文件与文件夹 → 允许本软件访问「可移除的宗卷」，然后点「重新检查」。";

#[derive(Debug, Clone, Default)]
pub struct AppInfo {
    pub path: String,
    pub mode: String, // "steam" | "standalone" | ""
    pub valid: bool,
    pub state: String, // "ZH" | "ZHS" | "EN" | "?"
    pub state_err: String,
    pub version: String,
    pub has_official: bool,
    pub backup_path: String,
    pub has_v1: bool,
    pub running: bool,
    pub tools_ok: bool,
    pub tools_dir: String,
}

#[derive(Debug, Clone, Default)]
pub struct GameVer {
    pub mode: String,
    pub local: String,
    pub local_date: String,
    pub server: String,
    pub server_ver: String,
    pub server_date: String,
    pub newer: bool,
    pub steam_pending: bool,
    pub cached: bool,
    pub err: String,
}

#[derive(Debug, Clone, Default)]
pub struct WatchStatus {
    pub needs_repatch: bool,
    pub last_lang: String,
    pub last_build: String,
    pub cur_build: String,
    pub last_at: String,
    pub msg: String,
}

#[derive(Debug, Clone, Default)]
pub struct BackupInfo {
    pub exists: bool,
    pub created_at: String,
    pub build: String,
    pub size_mb: f64,
    pub verified: bool,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PreflightItem {
    pub name: String,
    pub ok: bool,
    pub hard: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub struct Preflight {
    pub ok: bool,
    pub items: Vec<PreflightItem>,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SteamManifest {
    #[serde(default)]
    host_bundle: String,
    #[serde(default)]
    files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct SteamFileSig {
    #[serde(default)]
    size: u64,
    #[serde(default)]
    sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct SteamPatchedState {
    #[serde(default)]
    build: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    ggg_version: String,
    #[serde(default)]
    files: BTreeMap<String, SteamFileSig>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct BackupMeta {
    #[serde(default)]
    created_at: String,
    #[serde(default)]
    mode: String,
    #[serde(default)]
    build: String,
    #[serde(default)]
    files: BTreeMap<String, SteamFileSig>,
}

pub enum TaskEvent {
    Line(String),
    Cancellable(bool),
    Finished { done_state: String },
}

pub fn file_exists(p: &Path) -> bool {
    p.metadata().map(|m| m.is_file()).unwrap_or(false)
}

pub fn game_mode(dir: &Path) -> &'static str {
    if dir.as_os_str().is_empty() {
        return "";
    }
    if file_exists(&dir.join("Content.ggpk")) && file_exists(&dir.join(APP_EXE)) {
        return "standalone";
    }
    if file_exists(&dir.join("Bundles2/_.index.bin")) && file_exists(&dir.join(STEAM_EXE)) {
        return "steam";
    }
    ""
}

pub fn valid_game(dir: &Path) -> bool {
    !game_mode(dir).is_empty()
}

fn steam_libraries() -> Vec<PathBuf> {
    static RE_PATH: OnceLock<Regex> = OnceLock::new();
    let re = RE_PATH.get_or_init(|| Regex::new(r#""path"\s+"([^"]+)""#).unwrap());
    let mut libs = Vec::new();
    let mut push_unique = |raw: &str| {
        let norm = raw.replace("\\\\", "/");
        let p = PathBuf::from(norm);
        if !p.as_os_str().is_empty() && !libs.contains(&p) {
            libs.push(p);
        }
    };
    let def = home_dir().join("Library/Application Support/Steam");
    push_unique(&def.to_string_lossy());
    if let Ok(txt) = fs::read_to_string(def.join("steamapps/libraryfolders.vdf")) {
        for cap in re.captures_iter(&txt) {
            push_unique(&cap[1]);
        }
    }
    libs
}

pub fn detect_game() -> PathBuf {
    let cfg = load_app_config();
    if !cfg.path.is_empty() {
        let p = PathBuf::from(&cfg.path);
        if valid_game(&p) {
            return p;
        }
    }
    let mut cands = Vec::new();
    for d in [
        home_dir().join("Library/Application Support/Path of Exile 2"),
        PathBuf::from("/Applications/Path of Exile 2"),
    ] {
        if valid_game(&d) {
            cands.push(d);
        }
    }
    for lib in steam_libraries() {
        let d = lib.join("steamapps/common/Path of Exile 2");
        if valid_game(&d) {
            cands.push(d);
        }
    }
    if cands.len() <= 1 {
        return cands.into_iter().next().unwrap_or_default();
    }
    for d in &cands {
        let (st, _) = read_state(d);
        if matches!(st.as_str(), "EN" | "ZH" | "ZHS") {
            return d.clone();
        }
    }
    cands.into_iter().next().unwrap_or_default()
}

pub fn save_game_path(p: &Path) {
    let mut cfg = load_app_config();
    cfg.path = p.to_string_lossy().to_string();
    let _ = save_app_config(&cfg);
}

pub fn game_running() -> bool {
    let Ok(out) = Command::new("/bin/ps").args(["-axo", "comm="]).output() else {
        return false;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().any(|l| {
        Path::new(l.trim()).file_name().and_then(|s| s.to_str()) == Some("Path of Exile 2")
    })
}

pub fn tail_lines(s: &str, n: usize) -> Vec<String> {
    let mut out: Vec<String> = s
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(ToString::to_string)
        .collect();
    if out.len() > n {
        out.drain(0..out.len() - n);
    }
    out
}

pub fn read_state(dir: &Path) -> (String, String) {
    read_state_native(dir)
}

pub fn build_app_info(dir: &Path, cached_state: Option<(String, String)>) -> AppInfo {
    let mode = game_mode(dir);
    let mut info = AppInfo {
        path: dir.to_string_lossy().to_string(),
        mode: mode.to_string(),
        valid: !mode.is_empty(),
        state: "?".to_string(),
        version: APP_VERSION.to_string(),
        running: game_running(),
        tools_ok: true,
        tools_dir: "built-in Rust + Oodle Kraken".to_string(),
        ..Default::default()
    };
    if info.valid {
        if mode == "steam" {
            let bak = dir.join(STEAM_BACKUP_DIR);
            info.has_official = file_exists(&bak.join("manifest.json"));
            info.backup_path = bak.to_string_lossy().to_string();
        } else {
            let bak = dir.join("Content.ggpk.official");
            info.has_official = file_exists(&bak);
            info.backup_path = bak.to_string_lossy().to_string();
            info.has_v1 = file_exists(&dir.join("Content.ggpk.zh-v1"));
        }
        let (st, err) = cached_state.unwrap_or_else(|| read_state(dir));
        info.state = st;
        info.state_err = err;
    }
    info
}

pub fn is_localized(st: &str) -> bool {
    matches!(st, "ZH" | "ZHS")
}

pub fn copy_file_atomic(src: &Path, dst: &Path) -> Result<(), String> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut input = File::open(src).map_err(|e| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            MSG_PERM.to_string()
        } else {
            e.to_string()
        }
    })?;
    let tmp = PathBuf::from(format!("{}.poe2zh.tmp", dst.to_string_lossy()));
    let _ = fs::remove_file(&tmp);
    let mut output = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&tmp)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                MSG_PERM.to_string()
            } else {
                e.to_string()
            }
        })?;
    let copy_res = std::io::copy(&mut input, &mut output);
    if let Err(e) = copy_res {
        let _ = fs::remove_file(&tmp);
        let msg = e.to_string();
        if msg.contains("No space left") || msg.contains("no space left") {
            return Err("磁盘空间不足（Steam 版至少要留 500 MB），清出空间后再试。".to_string());
        }
        return Err(msg);
    }
    if let Err(e) = output.sync_all() {
        let _ = fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    drop(output);
    fs::rename(&tmp, dst).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

fn clone_apfs(src: &Path, dst: &Path) -> Result<(), String> {
    let tmp = PathBuf::from(format!("{}.tmp", dst.to_string_lossy()));
    let _ = fs::remove_file(&tmp);
    let out = Command::new("/bin/cp")
        .arg("-c")
        .arg(src)
        .arg(&tmp)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        let _ = fs::remove_file(&tmp);
        let o = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let o = o.trim();
        if o.contains("No space left") {
            return Err("磁盘空间不足（至少要留 2 GB），清出空间后再试。".to_string());
        }
        if o.contains("not supported") || o.contains("clonefile") {
            return Err(format!(
                "游戏所在的磁盘不是 APFS 格式（例如 exFAT 移动硬盘），无法使用克隆。请把游戏装在系统盘。原始错误：{}",
                o
            ));
        }
        if o.contains("Operation not permitted") || o.contains("Permission denied") {
            return Err(MSG_PERM.to_string());
        }
        return Err(format!("复制失败：{}", o));
    }
    fs::rename(&tmp, dst).map_err(|e| e.to_string())
}

pub fn file_sha256(p: &Path) -> Result<String, String> {
    let mut f = File::open(p).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|b| format!("{:02x}", b)).collect())
}

pub fn read_tail_bytes(path: &Path, max_bytes: u64) -> Result<String, std::io::Error> {
    let mut f = File::open(path)?;
    let size = f.metadata()?.len();
    let off = size.saturating_sub(max_bytes);
    f.seek(SeekFrom::Start(off))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// HTTPS GET using system `/usr/bin/curl` (automatically respects macOS certs and system proxies).
pub fn http_get_bytes(
    url: &str,
    headers: &[(&str, &str)],
    timeout_secs: u64,
) -> Result<(u16, Vec<u8>), String> {
    let tmp = std::env::temp_dir().join(format!(
        "poe2zh-http-{}-{}.tmp",
        std::process::id(),
        Instant::now().elapsed().as_nanos()
    ));
    let mut cmd = Command::new("/usr/bin/curl");
    cmd.args([
        "-sS",
        "-L",
        "--max-time",
        &timeout_secs.to_string(),
        "-o",
        &tmp.to_string_lossy(),
        "-w",
        "%{http_code}",
    ]);
    for (k, v) in headers {
        cmd.arg("-H").arg(format!("{}: {}", k, v));
    }
    cmd.arg(url);
    let out = cmd.output().map_err(|e| format!("无法调用 curl：{}", e))?;
    let body = fs::read(&tmp).unwrap_or_default();
    let _ = fs::remove_file(&tmp);
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "网络请求失败".to_string()
        } else {
            err
        });
    }
    let code_str = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let code: u16 = code_str.parse().unwrap_or(0);
    Ok((code, body))
}

fn http_head_last_modified(url: &str, timeout_secs: u64) -> Option<DateTime<Utc>> {
    let ua = format!("poe2zh-helper/{}", APP_VERSION);
    let out = Command::new("/usr/bin/curl")
        .args([
            "-sS",
            "-I",
            "-L",
            "--max-time",
            &timeout_secs.to_string(),
            "-H",
            &format!("User-Agent: {}", ua),
            url,
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let txt = String::from_utf8_lossy(&out.stdout);
    let mut found = None;
    for line in txt.lines() {
        if let Some(rest) = line
            .strip_prefix("Last-Modified:")
            .or_else(|| line.strip_prefix("last-modified:"))
        {
            if let Ok(dt) = DateTime::parse_from_rfc2822(rest.trim()) {
                found = Some(dt.with_timezone(&Utc));
            }
        }
    }
    found
}

pub fn format_local_dt(dt: DateTime<Utc>) -> String {
    dt.with_timezone(&Local)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

pub fn format_system_time(st: std::time::SystemTime) -> String {
    let dt: DateTime<Local> = st.into();
    dt.format("%Y-%m-%d %H:%M").to_string()
}

fn read_steam_manifest(p: &Path) -> Result<SteamManifest, String> {
    let bytes = fs::read(p).map_err(|e| e.to_string())?;
    let m: SteamManifest = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if m.files.is_empty() {
        return Err("manifest.json 为空".to_string());
    }
    Ok(m)
}

fn steam_patched_state_file(bak_dir: &Path) -> PathBuf {
    bak_dir.join("patched_state.json")
}

fn backup_meta_path(g: &Path) -> PathBuf {
    if game_mode(g) == "steam" {
        g.join(STEAM_BACKUP_DIR).join("backup_meta.json")
    } else {
        g.join("Content.ggpk.official.meta.json")
    }
}

fn official_ver_file(g: &Path) -> PathBuf {
    if game_mode(g) == "steam" {
        g.join(STEAM_BACKUP_DIR).join("version")
    } else {
        g.join("Content.ggpk.official.version")
    }
}

fn official_ggg_ver_file(g: &Path) -> PathBuf {
    g.join(STEAM_BACKUP_DIR).join("ggg_version")
}

fn official_ver(g: &Path) -> String {
    fs::read_to_string(official_ver_file(g))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

fn official_ggg_ver(g: &Path) -> String {
    fs::read_to_string(official_ggg_ver_file(g))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

fn steam_build_ver(g: &Path) -> (String, String, Option<DateTime<Utc>>) {
    static RE_BUILD: OnceLock<Regex> = OnceLock::new();
    static RE_TARGET: OnceLock<Regex> = OnceLock::new();
    static RE_UPDATED: OnceLock<Regex> = OnceLock::new();
    let re_build = RE_BUILD.get_or_init(|| Regex::new(r#""buildid"\s+"(\d+)""#).unwrap());
    let re_target = RE_TARGET.get_or_init(|| Regex::new(r#""TargetBuildID"\s+"(\d+)""#).unwrap());
    let re_updated = RE_UPDATED.get_or_init(|| Regex::new(r#""LastUpdated"\s+"(\d+)""#).unwrap());

    let acf = g.join(format!("../../appmanifest_{}.acf", STEAM_APP_ID));
    let Ok(txt) = fs::read_to_string(&acf) else {
        return (String::new(), String::new(), None);
    };
    let local = re_build
        .captures(&txt)
        .map(|c| c[1].to_string())
        .unwrap_or_default();
    let target = re_target
        .captures(&txt)
        .map(|c| c[1].to_string())
        .unwrap_or_default();
    let updated = re_updated
        .captures(&txt)
        .and_then(|c| c[1].parse::<i64>().ok())
        .filter(|&s| s > 0)
        .and_then(|s| Utc.timestamp_opt(s, 0).single());
    (local, target, updated)
}

fn local_game_ver(g: &Path) -> String {
    static RE_ROOT: OnceLock<Regex> = OnceLock::new();
    let re = RE_ROOT
        .get_or_init(|| Regex::new(r"patch-poe2\.poecdn\.com/([0-9]+(?:\.[0-9]+)+)/").unwrap());
    let Ok(mut f) = File::open(g.join("Cache/Logs/Client.txt")) else {
        return String::new();
    };
    let Ok(meta) = f.metadata() else {
        return String::new();
    };
    let size = meta.len();
    let key = b"Web root: https://patch-poe2.poecdn.com/";
    let chunk: u64 = 8 << 20;
    let mut end = size;
    while end > 0 {
        let start = end.saturating_sub(chunk);
        let hi = (end + 128).min(size);
        let mut buf = vec![0u8; (hi - start) as usize];
        if f.seek(SeekFrom::Start(start)).is_err() || f.read_exact(&mut buf).is_err() {
            return String::new();
        }
        if let Some(pos) = buf.windows(key.len()).rposition(|w| w == key) {
            let slice = String::from_utf8_lossy(&buf[pos..]);
            if let Some(c) = re.captures(&slice) {
                return c[1].to_string();
            }
        }
        end = start;
    }
    String::new()
}

fn server_game_ver() -> Result<String, String> {
    static RE_ROOT: OnceLock<Regex> = OnceLock::new();
    let re = RE_ROOT
        .get_or_init(|| Regex::new(r"patch-poe2\.poecdn\.com/([0-9]+(?:\.[0-9]+)+)/").unwrap());
    let addr = PATCH_SERVER
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .next()
        .ok_or_else(|| "无法解析补丁服务器地址".to_string())?;
    let mut stream =
        TcpStream::connect_timeout(&addr, Duration::from_secs(6)).map_err(|e| e.to_string())?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(8)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(8)));
    stream.write_all(&[1, 6]).map_err(|e| e.to_string())?;
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0u8; 1024];
    while buf.len() < 8192 {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                let ascii: Vec<u8> = buf.iter().copied().filter(|&b| b != 0).collect();
                let s = String::from_utf8_lossy(&ascii);
                if let Some(c) = re.captures(&s) {
                    return Ok(c[1].to_string());
                }
            }
            Err(_) => break,
        }
    }
    Err("补丁服务器的回复里没有版本号".to_string())
}

fn build_game_ver(
    g: &Path,
    srv_ver: &str,
    srv_mod: Option<DateTime<Utc>>,
    srv_err: Option<&str>,
    cached: bool,
) -> GameVer {
    let mode = game_mode(g);
    if mode == "steam" {
        let (local, target, updated_at) = steam_build_ver(g);
        let mut r = GameVer {
            mode: mode.to_string(),
            local_date: updated_at.map(format_local_dt).unwrap_or_default(),
            cached,
            ..Default::default()
        };
        if !local.is_empty() {
            r.local = format!("Build {}", local);
        }
        let eff_ggg = if !r.local.is_empty() && official_ver(g) == r.local {
            official_ggg_ver(g)
        } else {
            String::new()
        };
        if srv_err.is_none() && !srv_ver.is_empty() {
            r.server_ver = srv_ver.to_string();
            r.server_date = srv_mod.map(format_local_dt).unwrap_or_default();
            let newer_by_ver = !eff_ggg.is_empty() && newer_than(srv_ver, &eff_ggg);
            let newer_by_time = match (updated_at, srv_mod) {
                (Some(loc), Some(sm)) => sm > loc + chrono::Duration::minutes(10),
                _ => false,
            };
            if newer_by_ver || newer_by_time {
                r.newer = true;
                r.server = format!("官方 {}", srv_ver);
            }
        } else if srv_err.is_some() {
            r.err = "查不到 GGG 线上版本".to_string();
        }
        if !target.is_empty() && target != "0" && target != local {
            r.server = format!("Build {}", target);
            r.newer = true;
            r.steam_pending = true;
        } else if !r.newer && !local.is_empty() && (!cached || !srv_ver.is_empty()) {
            r.server = r.local.clone();
        }
        return r;
    }

    let mut r = GameVer {
        mode: mode.to_string(),
        local: local_game_ver(g),
        cached,
        ..Default::default()
    };
    if let Ok(meta) = fs::metadata(g.join("Content.ggpk")) {
        if let Ok(mt) = meta.modified() {
            r.local_date = format_system_time(mt);
        }
    }
    if srv_err.is_some() {
        r.err = "查不到官方最新版本（网络不通？）".to_string();
        return r;
    }
    if !srv_ver.is_empty() {
        r.server = srv_ver.to_string();
        r.server_ver = srv_ver.to_string();
        r.server_date = srv_mod.map(format_local_dt).unwrap_or_default();
        r.newer = !r.local.is_empty() && newer_than(srv_ver, &r.local);
    }
    r
}

pub fn game_ver_cached(g: &Path) -> GameVer {
    if !valid_game(g) {
        return GameVer::default();
    }
    let (v, mod_s, _) = load_game_ver_cache();
    let mod_dt = mod_s
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Utc));
    build_game_ver(g, &v, mod_dt, None, true)
}

pub fn game_ver_refresh(g: &Path, force: bool) -> GameVer {
    if !valid_game(g) {
        return GameVer::default();
    }
    let (cv, cmod_s, cat_s) = load_game_ver_cache();
    let cmod = cmod_s
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Utc));
    let fresh_enough = !force
        && !cv.is_empty()
        && cat_s
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|at| (Utc::now() - at.with_timezone(&Utc)).num_seconds() < 60)
            .unwrap_or(false);
    if fresh_enough {
        return build_game_ver(g, &cv, cmod, None, false);
    }
    match server_game_ver() {
        Ok(v) => {
            let mod_dt = if v == cv && cmod.is_some() {
                cmod
            } else {
                http_head_last_modified(
                    &format!("https://patch-poe2.poecdn.com/{}/Bundles2/_.index.bin", v),
                    5,
                )
            };
            let mod_rfc = mod_dt.map(|d| d.to_rfc3339());
            save_game_ver_cache(&v, mod_rfc.as_deref(), &Utc::now().to_rfc3339());
            build_game_ver(g, &v, mod_dt, None, false)
        }
        Err(e) => build_game_ver(g, "", None, Some(&e), false),
    }
}

fn current_build(g: &Path) -> String {
    if game_mode(g) == "steam" {
        let (local, _, _) = steam_build_ver(g);
        if !local.is_empty() {
            return format!("Build {}", local);
        }
        String::new()
    } else {
        local_game_ver(g)
    }
}

fn index_sig(g: &Path) -> String {
    match game_mode(g) {
        "steam" => file_sha256(&g.join("Bundles2/_.index.bin"))
            .map(|h| format!("sha256:{}", h))
            .unwrap_or_default(),
        "standalone" => fs::metadata(g.join("Content.ggpk"))
            .ok()
            .map(|m| {
                let ts = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                format!("ggpk:{}:{}", m.len(), ts)
            })
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn record_baseline(g: &Path, lang: &str) {
    let mut cfg = load_app_config();
    if !lang.is_empty() {
        cfg.last_lang = lang.to_string();
        cfg.last_localized_at = Local::now().format("%Y-%m-%d %H:%M").to_string();
    }
    cfg.last_build = current_build(g);
    cfg.last_index_sig = index_sig(g);
    let _ = save_app_config(&cfg);
}

fn or_unknown(s: &str) -> &str {
    if s.is_empty() {
        "未知版本"
    } else {
        s
    }
}

pub fn watch_status(g: &Path, state: &str) -> WatchStatus {
    let cfg = load_app_config();
    let mut w = WatchStatus {
        last_lang: cfg.last_lang.clone(),
        last_build: cfg.last_build.clone(),
        last_at: cfg.last_localized_at.clone(),
        ..Default::default()
    };
    if !valid_game(g) {
        return w;
    }
    w.cur_build = current_build(g);
    let cur_sig = index_sig(g);
    let changed = (!cfg.last_build.is_empty()
        && !w.cur_build.is_empty()
        && cfg.last_build != w.cur_build)
        || (!cfg.last_index_sig.is_empty() && !cur_sig.is_empty() && cfg.last_index_sig != cur_sig);
    w.needs_repatch = !cfg.last_lang.is_empty() && state == "EN" && changed;
    if w.needs_repatch {
        let lang = if cfg.last_lang == "zhs" {
            "简中"
        } else {
            "繁中"
        };
        w.msg = format!(
            "检测到游戏已更新（{} → {}），汉化已被覆盖。点「一键重新汉化」恢复{}。",
            or_unknown(&cfg.last_build),
            or_unknown(&w.cur_build),
            lang
        );
    }
    w
}

fn write_backup_meta(g: &Path, rel_files: &[String]) {
    let mode = game_mode(g).to_string();
    let base = if mode == "steam" {
        g.join(STEAM_BACKUP_DIR)
    } else {
        g.to_path_buf()
    };
    let mut files = BTreeMap::new();
    for rel in rel_files {
        let fp = base.join(rel);
        let Ok(st) = fs::metadata(&fp) else { continue };
        let sha = if mode == "steam" {
            file_sha256(&fp).unwrap_or_default()
        } else {
            String::new()
        };
        files.insert(
            rel.clone(),
            SteamFileSig {
                size: st.len(),
                sha256: sha,
            },
        );
    }
    let meta = BackupMeta {
        created_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        mode,
        build: current_build(g),
        files,
    };
    if let Ok(mut s) = serde_json::to_string_pretty(&meta) {
        s.push('\n');
        let _ = write_atomic(&backup_meta_path(g), s.as_bytes());
    }
}

fn write_steam_patched_state(
    g: &Path,
    bak_dir: &Path,
    m: &SteamManifest,
    build: &str,
    ggg_ver: &str,
) -> Result<(), String> {
    let mut files = BTreeMap::new();
    for rel in &m.files {
        let fp = g.join(rel);
        let st = fs::metadata(&fp).map_err(|e| e.to_string())?;
        let sum = file_sha256(&fp)?;
        files.insert(
            rel.clone(),
            SteamFileSig {
                size: st.len(),
                sha256: sum,
            },
        );
    }
    let ps = SteamPatchedState {
        build: build.to_string(),
        ggg_version: ggg_ver.to_string(),
        files,
    };
    let mut s = serde_json::to_string_pretty(&ps).map_err(|e| e.to_string())?;
    s.push('\n');
    write_atomic(&steam_patched_state_file(bak_dir), s.as_bytes())
}

fn is_raw_uncompressed_bundle(p: &Path) -> bool {
    let Ok(mut f) = File::open(p) else {
        return false;
    };
    let mut hdr = [0u8; 16];
    if f.read_exact(&mut hdr).is_err() {
        return false;
    }
    let head_len = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]);
    if !(48..=(16 << 20)).contains(&head_len) {
        return false;
    }
    if f.seek(SeekFrom::Start(12 + head_len as u64)).is_err() {
        return false;
    }
    let mut magic = [0u8; 2];
    if f.read_exact(&mut magic).is_err() {
        return false;
    }
    magic == [0xcc, 0x06]
}

fn steam_backup_files_match_patched(g: &Path, bak_dir: &Path, m: &SteamManifest) -> (bool, String) {
    for rel in &m.files {
        if !file_exists(&bak_dir.join(rel)) {
            return (false, format!("备份目录缺少 {}", rel));
        }
    }
    if let Ok(bytes) = fs::read(steam_patched_state_file(bak_dir)) {
        let Ok(ps) = serde_json::from_slice::<SteamPatchedState>(&bytes) else {
            return (false, "patched_state.json 解析失败".to_string());
        };
        if ps.files.is_empty() {
            return (false, "patched_state.json 为空".to_string());
        }
        for rel in &m.files {
            let Some(want) = ps.files.get(rel) else {
                return (false, format!("指纹记录缺少 {}", rel));
            };
            if want.sha256.is_empty() {
                return (false, format!("指纹记录缺少 {}", rel));
            }
            let fp = g.join(rel);
            let Ok(st) = fs::metadata(&fp) else {
                return (false, format!("{} 大小已变化", rel));
            };
            if st.len() != want.size {
                return (false, format!("{} 大小已变化", rel));
            }
            match file_sha256(&fp) {
                Ok(got) if got.eq_ignore_ascii_case(&want.sha256) => {}
                _ => return (false, format!("{} 内容已被 Steam 修改", rel)),
            }
        }
        return (true, "SHA-256 指纹一致".to_string());
    }
    let Ok(mst) = fs::metadata(bak_dir.join("manifest.json")) else {
        return (false, "读取备份清单时间失败".to_string());
    };
    let Ok(mt) = mst.modified() else {
        return (false, "读取备份清单时间失败".to_string());
    };
    let limit = mt + Duration::from_secs(10);
    for rel in &m.files {
        let fp = g.join(rel);
        let Ok(fst) = fs::metadata(&fp) else {
            return (false, format!("{} 不存在", rel));
        };
        if fst.modified().map(|t| t > limit).unwrap_or(true) {
            return (false, format!("{} 在备份后被修改过", rel));
        }
        if !is_raw_uncompressed_bundle(&fp) {
            return (false, format!("{} 不是本工具生成的补丁包", rel));
        }
    }
    (
        true,
        "修改时间与补丁包格式一致（旧版备份兼容检测）".to_string(),
    )
}

pub fn verify_backup(g: &Path) -> BackupInfo {
    let mut info = BackupInfo::default();
    let mode = game_mode(g);
    if mode.is_empty() {
        info.lines.push("❌ 还没有找到游戏目录".to_string());
        return info;
    }
    let meta: Option<BackupMeta> = fs::read(backup_meta_path(g))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    if let Some(m) = &meta {
        info.created_at = m.created_at.clone();
        info.build = m.build.clone();
    }
    let mut ok = true;
    let mut total: u64 = 0;
    let mut check = |base: &Path, rel: &str| {
        let fp = base.join(rel);
        let Ok(st) = fs::metadata(&fp) else {
            ok = false;
            info.lines.push(format!("❌ 备份缺少或为空：{}", rel));
            return;
        };
        if st.len() == 0 {
            ok = false;
            info.lines.push(format!("❌ 备份缺少或为空：{}", rel));
            return;
        }
        total += st.len();
        if let Some(m) = &meta {
            if let Some(want) = m.files.get(rel) {
                if want.size != st.len() {
                    ok = false;
                    info.lines.push(format!(
                        "❌ {} 大小与备份记录不一致（记录 {}，实际 {}）",
                        rel,
                        want.size,
                        st.len()
                    ));
                    return;
                }
                if !want.sha256.is_empty() {
                    match file_sha256(&fp) {
                        Ok(got) if got.eq_ignore_ascii_case(&want.sha256) => {}
                        _ => {
                            ok = false;
                            info.lines
                                .push(format!("❌ {} 指纹与备份记录不一致，备份可能已损坏", rel));
                            return;
                        }
                    }
                }
            }
        }
        info.lines.push(format!("✅ {} 完整", rel));
    };

    if mode == "steam" {
        let bak_dir = g.join(STEAM_BACKUP_DIR);
        let Ok(m) = read_steam_manifest(&bak_dir.join("manifest.json")) else {
            info.lines
                .push("⚠️ 尚未生成英文原版备份（首次点击「一键汉化」后会自动创建）".to_string());
            return info;
        };
        info.exists = true;
        for rel in &m.files {
            check(&bak_dir, rel);
        }
    } else {
        if !file_exists(&g.join("Content.ggpk.official")) {
            info.lines
                .push("⚠️ 尚未生成英文原版备份（首次点击「一键汉化」后会自动创建）".to_string());
            return info;
        }
        info.exists = true;
        check(g, "Content.ggpk.official");
    }

    info.size_mb = total as f64 / 1024.0 / 1024.0;
    info.verified = ok;
    if meta.is_none() {
        info.lines.push(
            "（旧版备份没有指纹记录，仅校验文件存在与大小；下次汉化时会自动补记）".to_string(),
        );
    }
    let header = if ok {
        let when = if info.created_at.is_empty() {
            String::new()
        } else {
            format!(" · 备份于 {}", info.created_at)
        };
        format!(
            "✅ 备份完整：{} · {:.0} MB{}",
            or_unknown(&info.build),
            info.size_mb,
            when
        )
    } else {
        "❌ 备份不完整，建议先在 Steam 验证游戏文件完整性（官网版用官方启动器修复）后重新汉化"
            .to_string()
    };
    info.lines.insert(0, header);
    info
}

fn disk_free_mb(path: &Path) -> Result<u64, String> {
    let out = Command::new("/bin/df")
        .arg("-k")
        .arg(path)
        .output()
        .map_err(|e| e.to_string())?;
    let txt = String::from_utf8_lossy(&out.stdout);
    let last = txt.trim().lines().last().ok_or("df 输出异常")?;
    let fields: Vec<&str> = last.split_whitespace().collect();
    if fields.len() < 4 {
        return Err("df 输出异常".to_string());
    }
    let avail_kb: u64 = fields[3]
        .parse()
        .map_err(|e: std::num::ParseIntError| e.to_string())?;
    Ok(avail_kb / 1024)
}

pub fn preflight_checks(g: &Path, state: &str) -> Preflight {
    let mut pf = Preflight::default();
    let mut add = |name: &str, ok: bool, hard: bool, detail: String| {
        pf.items.push(PreflightItem {
            name: name.to_string(),
            ok,
            hard,
            detail,
        });
    };
    let mode = game_mode(g);
    add(
        "游戏目录",
        !mode.is_empty(),
        true,
        match mode {
            "steam" => "Steam 版",
            "standalone" => "官网独立版",
            _ => "未识别到有效的游戏目录",
        }
        .to_string(),
    );
    if mode.is_empty() {
        pf.lines = preflight_lines(&pf);
        return pf;
    }
    add(
        "内置引擎",
        true,
        true,
        "Rust 原生 + Oodle Kraken（免 Python）".to_string(),
    );
    let running = game_running();
    add(
        "游戏未运行",
        !running,
        true,
        if running {
            "请先完全退出游戏和启动器"
        } else {
            "游戏与启动器已退出"
        }
        .to_string(),
    );
    let (idx_rel, need_mb) = if mode == "standalone" {
        ("Content.ggpk", 2048u64)
    } else {
        ("Bundles2/_.index.bin", 500u64)
    };
    match File::open(g.join(idx_rel)) {
        Err(e) => {
            let detail = if e.kind() == std::io::ErrorKind::PermissionDenied {
                MSG_PERM.to_string()
            } else {
                format!("打不开 {}：{}", idx_rel, e)
            };
            add("数据包位置", false, true, detail);
        }
        Ok(f) => {
            let size = f.metadata().map(|m| m.len()).unwrap_or(0);
            if size == 0 {
                add(
                    "数据包位置",
                    false,
                    true,
                    format!(
                        "{} 为空，游戏可能未下载完整，请先在 Steam/官方启动器修复",
                        idx_rel
                    ),
                );
            } else {
                add(
                    "数据包位置",
                    true,
                    true,
                    format!("{}（{:.0} MB）", idx_rel, size as f64 / 1024.0 / 1024.0),
                );
            }
        }
    }
    if mode == "steam" {
        let count = fs::read_dir(g.join("Bundles2"))
            .map(|it| it.count())
            .unwrap_or(0);
        add(
            "Bundles2 分包",
            count > 0,
            true,
            if count > 0 {
                format!("共 {} 个文件", count)
            } else {
                "Bundles2 目录不可读或为空，游戏可能未下载完整".to_string()
            },
        );
    }
    match disk_free_mb(g) {
        Ok(free) => add(
            "磁盘空间",
            free >= need_mb,
            true,
            format!("剩余 {} MB，需要至少 {} MB", free, need_mb),
        ),
        Err(_) => add(
            "磁盘空间",
            true,
            false,
            "无法读取剩余空间，跳过此项".to_string(),
        ),
    }
    if is_localized(state) {
        let bi = verify_backup(g);
        let ok = bi.exists && bi.verified;
        add(
            "原版备份",
            ok,
            true,
            if ok {
                "备份完整，可基于原版重新生成"
            } else {
                "当前已是中文版但原版备份不完整，请先验证游戏文件完整性"
            }
            .to_string(),
        );
    } else if state == "EN" {
        add(
            "原版备份",
            true,
            false,
            "当前英文原版，汉化前会自动备份".to_string(),
        );
    }
    pf.ok = pf.items.iter().all(|it| !it.hard || it.ok);
    pf.lines = preflight_lines(&pf);
    pf
}

fn preflight_lines(pf: &Preflight) -> Vec<String> {
    let mut lines = vec!["兼容性预检：".to_string()];
    for it in &pf.items {
        let mark = if it.ok { "✅" } else { "❌" };
        lines.push(format!("{} {}：{}", mark, it.name, it.detail));
    }
    if pf.ok {
        lines.push("✅ 预检通过，可以汉化。".to_string());
    } else {
        lines.push(
            "❌ 预检未通过，已阻止汉化（游戏文件未被改动）。按上面 ❌ 的说明处理后再试。"
                .to_string(),
        );
    }
    lines
}

pub fn diagnose_logs(g: &Path, state: &str) -> Result<Vec<String>, String> {
    static RE_DIAG: OnceLock<Regex> = OnceLock::new();
    let re_diag =
        RE_DIAG.get_or_init(|| Regex::new(r"Path of Exile 2-(\d{4}-\d{2}-\d{2}-\d{6})").unwrap());
    if !valid_game(g) {
        return Err("还没有找到游戏目录".to_string());
    }
    let mode = game_mode(g);
    let mut out = vec![format!(
        "开始体检：{} 模式 · 状态={} · 助手=v{}",
        mode, state, APP_VERSION
    )];

    if mode == "steam" {
        let bak_dir = g.join(STEAM_BACKUP_DIR);
        match read_steam_manifest(&bak_dir.join("manifest.json")) {
            Err(_) => out.push("⚠️ Steam 原版备份不存在（首次汉化时会自动创建）".to_string()),
            Ok(bm) => {
                let (local, _, _) = steam_build_ver(g);
                let ov = official_ver(g);
                out.push(format!(
                    "  备份 Build：{} · 当前 Steam Build：Build {} · 目标分包：{}",
                    ov, local, bm.host_bundle
                ));
                let (ok, reason) = steam_backup_files_match_patched(g, &bak_dir, &bm);
                if ok {
                    out.push(format!("  补丁指纹：正常（{}）", reason));
                } else if state == "EN" {
                    out.push("  补丁指纹：当前为英文原版".to_string());
                } else {
                    out.push(format!("⚠️ 补丁指纹提示：{}", reason));
                }
            }
        }
    }

    let lp = log_path();
    match fs::read_to_string(&lp) {
        Err(_) => out.push("  最近一次汉化日志：暂无".to_string()),
        Ok(txt) => {
            let when = fs::metadata(&lp)
                .ok()
                .and_then(|m| m.modified().ok())
                .map(format_system_time)
                .unwrap_or_default();
            let verdict = if txt.contains("OVERALL: PASS") {
                "OVERALL: PASS"
            } else if txt.contains("OVERALL: FAIL") {
                "OVERALL: FAIL"
            } else {
                "未见 OVERALL 结论"
            };
            out.push(format!("  最近汉化日志（{}）：{}", when, verdict));
            for ln in txt.lines().map(str::trim) {
                if ln.contains("opencc t2s chars")
                    || ln.contains("0 corrupted")
                    || ln.contains("main quests marked")
                    || ln.contains("Quest Tracker fonts")
                {
                    out.push(format!("  {}", ln));
                }
            }
        }
    }

    let client_log = g.join("Cache/Logs/Client.txt");
    match read_tail_bytes(&client_log, 512 << 10) {
        Err(_) => out.push("  Client.txt：未找到".to_string()),
        Ok(tail) => {
            let c_wstr = tail.matches("Unable to convert wstring to string").count();
            let c_gen = tail.matches("[Failed to generate message]").count();
            let c_epk = tail.matches("Using fallback EPK file").count();
            let c_net = tail.matches("DeserialisationFailure").count();
            if c_wstr == 0 && c_gen == 0 && c_epk == 0 && c_net == 0 {
                out.push("  Client.txt 尾部 512 KB：未发现异常错误".to_string());
            } else {
                if c_wstr > 0 || c_gen > 0 || c_epk > 0 {
                    out.push(format!(
                        "⚠️ Client.txt 检测到资源/编码错误：wstring={}，FailedMsg={}，MissingEPK={}（建议用最新版重打简中）",
                        c_wstr, c_gen, c_epk
                    ));
                }
                if c_net > 0 {
                    out.push(format!(
                        "⚠️ Client.txt 检测到已知 Mac 聊天反序列化错误：{} 次（建议游戏内输入 /dnd）",
                        c_net
                    ));
                }
            }
        }
    }

    let diag_dir = home_dir().join("Library/Logs/DiagnosticReports");
    if let Ok(ents) = fs::read_dir(&diag_dir) {
        let mut reports: Vec<String> = ents
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.starts_with("Path of Exile 2-") && n.ends_with(".ips"))
            .collect();
        reports.sort();
        if reports.is_empty() {
            out.push("  崩溃报告：无".to_string());
        } else {
            let last = reports.last().unwrap();
            let label = re_diag
                .captures(last)
                .map(|c| c[1].to_string())
                .unwrap_or_else(|| last.clone());
            out.push(format!(
                "  崩溃报告：共 {} 份，最新为 {}",
                reports.len(),
                label
            ));
        }
    }

    let ini = get_game_ini(g);
    if ini.exists {
        let perf = if ini.perf_compact { "single" } else { "all" };
        out.push(format!(
            "  画面配置：{}×{} · {} ({}) · 屏幕空间特效={} · F1面板={} · 物品英文={} · 技能英文={}",
            ini.width,
            ini.height,
            ini.upscale,
            ini.upscale_quality,
            ini.screenspace,
            perf,
            ini.eng_items,
            ini.eng_skills
        ));
    }
    if let Ok(fs_list) = crate::filters::list_filters(g) {
        out.push(format!(
            "  物品过滤器：已安装 {} 个（{}）",
            fs_list.len(),
            crate::filters::filters_dir(g).to_string_lossy()
        ));
    }
    out.push("✅ 体检完成（纯只读检查，未改动任何文件）。".to_string());
    Ok(out)
}

fn acquire_lock(g: &Path) -> Result<File, String> {
    if !valid_game(g) {
        return Err("还没有找到游戏目录".to_string());
    }
    if game_running() {
        return Err("请先完全退出游戏和启动器".to_string());
    }
    let lf = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(g.join(".poe2zh.lock"))
        .map_err(|e| e.to_string())?;
    let rc = unsafe { libc::flock(lf.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        return Err("上一次的汉化/还原还在后台进行，请等一两分钟再试".to_string());
    }
    Ok(lf)
}

fn fail_with_log(msg: &str, lp: &Path, emit: &(dyn Fn(TaskEvent) + Send + Sync)) -> String {
    let body = fs::read_to_string(lp).unwrap_or_default();
    let tail = tail_lines(&body, 6);
    emit(TaskEvent::Line(format!(
        "❌ {}。完整日志：{}（反馈问题时请附上）",
        msg,
        lp.to_string_lossy()
    )));
    if !tail.is_empty() {
        emit(TaskEvent::Line("—— 日志末尾 ——".to_string()));
        for l in tail {
            emit(TaskEvent::Line(l));
        }
    }
    emit(TaskEvent::Line("（游戏文件没有被改动）".to_string()));
    msg.to_string()
}

enum TaskErr {
    Cancelled,
    Msg(String),
}

pub fn run_localize_task(
    g: PathBuf,
    sc: bool,
    cancel_flag: Arc<AtomicBool>,
    emit: impl Fn(TaskEvent) + Send + Sync,
) {
    let say = |m: String| emit(TaskEvent::Line(m));
    let done_state = if sc { "ZHS" } else { "ZH" };
    let _lock = match acquire_lock(&g) {
        Ok(f) => f,
        Err(e) => {
            say(format!("❌ {}", e));
            emit(TaskEvent::Finished {
                done_state: String::new(),
            });
            return;
        }
    };

    let res = localize_inner(&g, sc, &cancel_flag, &emit);
    match res {
        Ok(()) => {
            record_baseline(&g, if sc { "zhs" } else { "zh" });
            emit(TaskEvent::Finished {
                done_state: done_state.to_string(),
            });
        }
        Err(TaskErr::Cancelled) => {
            say("⚠️ 已取消本次任务（游戏文件未被改动）。".to_string());
            emit(TaskEvent::Finished {
                done_state: String::new(),
            });
        }
        Err(TaskErr::Msg(e)) => {
            if !e.is_empty() {
                say(format!("❌ {}", e));
                say("（游戏文件没有被改动）".to_string());
            }
            emit(TaskEvent::Finished {
                done_state: String::new(),
            });
        }
    }
}

fn localize_inner(
    g: &Path,
    sc: bool,
    cancel_flag: &AtomicBool,
    emit: &(dyn Fn(TaskEvent) + Send + Sync),
) -> Result<(), TaskErr> {
    if game_mode(g) == "steam" {
        return localize_steam(g, sc, cancel_flag, emit);
    }

    let lang_label = if sc {
        "简体中文（OpenCC 繁转简）"
    } else {
        "繁体中文"
    };
    let ggpk = g.join("Content.ggpk");
    let off = g.join("Content.ggpk.official");
    let pt = g.join("Content.ggpk.patchtest");
    if cancel_flag.load(Ordering::Relaxed) {
        return Err(TaskErr::Cancelled);
    }
    emit(TaskEvent::Line("检查当前状态……".into()));
    let (st, why) = read_state(g);
    let pf = preflight_checks(g, &st);
    for l in &pf.lines {
        emit(TaskEvent::Line(l.clone()));
    }
    if !pf.ok {
        return Err(TaskErr::Msg("预检未通过".into()));
    }
    emit(TaskEvent::Line("检查游戏版本……".into()));
    let gv = game_ver_refresh(g, true);
    if cancel_flag.load(Ordering::Relaxed) {
        return Err(TaskErr::Cancelled);
    }
    match st.as_str() {
        "EN" => {
            if gv.newer {
                return Err(TaskErr::Msg(format!(
                    "官方已发布游戏更新（本机 {} → 最新 {}）。请先点「进入游戏」用官方启动器更新，下载完后完全退出启动器（Cmd+Q），再回来汉化",
                    gv.local, gv.server
                )));
            }
            emit(TaskEvent::Line(
                "当前是英文原版，先保存英文原版副本（APFS 克隆）……".into(),
            ));
            clone_apfs(&ggpk, &off).map_err(TaskErr::Msg)?;
            if !gv.local.is_empty() {
                let _ = fs::write(official_ver_file(g), format!("{}\n", gv.local));
            } else {
                let _ = fs::remove_file(official_ver_file(g));
            }
            write_backup_meta(g, &["Content.ggpk.official".to_string()]);
        }
        "ZH" | "ZHS" => {
            if !file_exists(&off) {
                return Err(TaskErr::Msg(
                    "当前已是中文版，但找不到英文原版副本 Content.ggpk.official".into(),
                ));
            }
            let ov = official_ver(g);
            if !ov.is_empty() && !gv.local.is_empty() && ov != gv.local {
                return Err(TaskErr::Msg(format!(
                    "游戏已更新到 {}，但英文原版副本还是 {} 版，请先点「还原英文」再用官方启动器更新。",
                    gv.local, ov
                )));
            }
            if gv.newer {
                return Err(TaskErr::Msg(format!(
                    "官方已发布游戏更新（本机 {} → 最新 {}）。请先点「还原英文」更新后再回来汉化",
                    gv.local, gv.server
                )));
            }
            emit(TaskEvent::Line(format!(
                "当前已是中文版，将基于英文原版副本重新生成{}。",
                lang_label
            )));
        }
        _ => return Err(TaskErr::Msg(why)),
    }

    emit(TaskEvent::Line(format!(
        "生成测试副本并打补丁（{} · 原生 Rust）……",
        lang_label
    )));
    let _ = fs::remove_file(&pt);
    clone_apfs(&off, &pt).map_err(TaskErr::Msg)?;
    let lp = log_path();
    let job = PatchJobConfig {
        steam_mode: false,
        game_dir: g.to_path_buf(),
        target: pt.clone(),
        source_overlay: None,
        sc_mode: sc,
        opts: load_app_config().opts,
    };
    let forward = |line: String| emit(TaskEvent::Line(line));
    if let Err(err) = run_patch_and_verify(&job, &lp, &forward, cancel_flag) {
        let _ = fs::remove_file(&pt);
        if cancel_flag.load(Ordering::Relaxed) || err == "已手动取消" {
            return Err(TaskErr::Cancelled);
        }
        fail_with_log(&err, &lp, emit);
        return Err(TaskErr::Msg(String::new()));
    }
    if cancel_flag.load(Ordering::Relaxed) {
        let _ = fs::remove_file(&pt);
        return Err(TaskErr::Cancelled);
    }
    emit(TaskEvent::Cancellable(false));
    fs::rename(&pt, &ggpk).map_err(|e| TaskErr::Msg(e.to_string()))?;
    emit(TaskEvent::Line(format!(
        "✅ 已切换为{}。请用本软件的「进入游戏」启动，不要用官方启动器。",
        lang_label
    )));
    Ok(())
}

fn localize_steam(
    g: &Path,
    sc: bool,
    cancel_flag: &AtomicBool,
    emit: &(dyn Fn(TaskEvent) + Send + Sync),
) -> Result<(), TaskErr> {
    let (lang_label, short_label) = if sc {
        ("简体中文（OpenCC 繁转简）", "简中")
    } else {
        ("繁体中文", "繁中")
    };
    let bak_dir = g.join(STEAM_BACKUP_DIR);
    let bak_manifest = bak_dir.join("manifest.json");
    let staging = g.join(STEAM_STAGE_DIR);

    emit(TaskEvent::Line(format!(
        "检查当前状态（Steam 版 · {} · 原生 Rust）……",
        short_label
    )));
    if cancel_flag.load(Ordering::Relaxed) {
        return Err(TaskErr::Cancelled);
    }
    let (st, why) = read_state(g);
    let pf = preflight_checks(g, &st);
    for l in &pf.lines {
        emit(TaskEvent::Line(l.clone()));
    }
    if !pf.ok {
        return Err(TaskErr::Msg("预检未通过".into()));
    }
    emit(TaskEvent::Line("检查 Steam 游戏版本……".into()));
    let gv = game_ver_refresh(g, true);
    if cancel_flag.load(Ordering::Relaxed) {
        return Err(TaskErr::Cancelled);
    }

    let mut source_overlay = None::<PathBuf>;
    let mut reused_across_build = false;
    match st.as_str() {
        "EN" => {
            if gv.steam_pending {
                return Err(TaskErr::Msg(format!(
                    "Steam 有待安装的游戏更新（本机 {} → 最新 {}）。请先在 Steam 完成更新后再汉化",
                    gv.local, gv.server
                )));
            }
            if gv.newer && !gv.server_ver.is_empty() {
                emit(TaskEvent::Line(format!(
                    "⚠️ 提示：GGG 线上最新为 {}，但 Steam 当前无待装更新，将继续为本机当前版本汉化。",
                    gv.server_ver
                )));
            }
            emit(TaskEvent::Line(
                "当前是英文原版，将在核对通过后自动备份原版索引与目标分包（约 145 MB，支持 APFS 与 exFAT）。"
                    .into(),
            ));
        }
        "ZH" | "ZHS" => {
            let bm = read_steam_manifest(&bak_manifest).map_err(|_| {
                TaskErr::Msg(
                    "当前已是中文版，但找不到英文原版备份 .poe2zh-official/manifest.json。请在 Steam 中「验证游戏文件的完整性」还原英文后再重新汉化"
                        .into(),
                )
            })?;
            if gv.steam_pending {
                return Err(TaskErr::Msg(format!(
                    "Steam 有待安装的游戏更新（本机 {} → 最新 {}）。请先点「还原英文」，在 Steam 更新完成后再回来汉化",
                    gv.local, gv.server
                )));
            }
            let ov = official_ver(g);
            if !ov.is_empty() && !gv.local.is_empty() && ov != gv.local {
                emit(TaskEvent::Line(format!(
                    "检测到 Steam Build 变更（{} → {}），正在校验补丁指纹以判断是否可免验证复用备份……",
                    ov, gv.local
                )));
                let (ok, reason) = steam_backup_files_match_patched(g, &bak_dir, &bm);
                if ok {
                    reused_across_build = true;
                    emit(TaskEvent::Line(format!(
                        "⚠️ 校验通过（{}）：Steam 未改动索引与目标分包，免去 136 GB 验证直接复用备份并更新版本记录。",
                        reason
                    )));
                } else {
                    return Err(TaskErr::Msg(format!(
                        "Steam 游戏已更新到 {}，英文原版备份是 {} 版且无法确认文件未被改动（{}）。请先在 Steam「验证游戏文件的完整性」后再重新汉化",
                        gv.local, ov, reason
                    )));
                }
            } else if gv.newer && !gv.server_ver.is_empty() {
                emit(TaskEvent::Line(format!(
                    "⚠️ 提示：GGG 线上最新为 {}，但 Steam 当前无待装更新，将继续基于现有备份重新生成。",
                    gv.server_ver
                )));
            }
            source_overlay = Some(bak_dir.clone());
            if !reused_across_build {
                emit(TaskEvent::Line(format!(
                    "当前已是中文版，将基于英文原版备份重新生成{}。",
                    lang_label
                )));
            }
        }
        _ => return Err(TaskErr::Msg(why)),
    }

    emit(TaskEvent::Line(format!(
        "在临时目录生成并核对{}补丁……",
        short_label
    )));
    let _ = fs::remove_dir_all(&staging);
    let lp = log_path();
    let job = PatchJobConfig {
        steam_mode: true,
        game_dir: g.to_path_buf(),
        target: staging.clone(),
        source_overlay,
        sc_mode: sc,
        opts: load_app_config().opts,
    };
    let forward = |line: String| emit(TaskEvent::Line(line));
    if let Err(err) = run_patch_and_verify(&job, &lp, &forward, cancel_flag) {
        let _ = fs::remove_dir_all(&staging);
        if cancel_flag.load(Ordering::Relaxed) || err == "已手动取消" {
            return Err(TaskErr::Cancelled);
        }
        fail_with_log(&err, &lp, emit);
        return Err(TaskErr::Msg(String::new()));
    }
    if cancel_flag.load(Ordering::Relaxed) {
        let _ = fs::remove_dir_all(&staging);
        return Err(TaskErr::Cancelled);
    }

    let m = read_steam_manifest(&staging.join("manifest.json")).map_err(|e| {
        let _ = fs::remove_dir_all(&staging);
        TaskErr::Msg(format!("读取补丁清单失败：{}", e))
    })?;

    emit(TaskEvent::Cancellable(false));

    if st == "EN" {
        emit(TaskEvent::Line(
            "保存英文原版备份（仅备份改动的 2 个文件）……".into(),
        ));
        let _ = fs::remove_dir_all(&bak_dir);
        for rel in &m.files {
            if let Err(e) = copy_file_atomic(&g.join(rel), &bak_dir.join(rel)) {
                let _ = fs::remove_dir_all(&bak_dir);
                let _ = fs::remove_dir_all(&staging);
                return Err(TaskErr::Msg(format!("备份英文原版失败：{}", e)));
            }
        }
        if let Err(e) = copy_file_atomic(&staging.join("manifest.json"), &bak_manifest) {
            let _ = fs::remove_dir_all(&bak_dir);
            let _ = fs::remove_dir_all(&staging);
            return Err(TaskErr::Msg(format!("写入备份清单失败：{}", e)));
        }
        if !gv.local.is_empty() {
            let _ = fs::write(official_ver_file(g), format!("{}\n", gv.local));
        } else {
            let _ = fs::remove_file(official_ver_file(g));
        }
        if !gv.server_ver.is_empty() {
            let _ = fs::write(official_ggg_ver_file(g), format!("{}\n", gv.server_ver));
        } else {
            let _ = fs::remove_file(official_ggg_ver_file(g));
        }
        write_backup_meta(g, &m.files);
    }

    emit(TaskEvent::Line(format!(
        "写入{}文件到 Steam 目录……",
        short_label
    )));
    let mut index_rel: Option<&str> = None;
    for rel in &m.files {
        if rel.to_ascii_lowercase().ends_with("_.index.bin") {
            index_rel = Some(rel);
            continue;
        }
        if let Err(e) = copy_file_atomic(&staging.join(rel), &g.join(rel)) {
            let _ = fs::remove_dir_all(&staging);
            return Err(TaskErr::Msg(format!("写入 {} 失败：{}", rel, e)));
        }
    }
    if let Some(idx) = index_rel {
        if let Err(e) = copy_file_atomic(&staging.join(idx), &g.join(idx)) {
            let _ = fs::remove_dir_all(&staging);
            return Err(TaskErr::Msg(format!("写入 {} 失败：{}", idx, e)));
        }
    }
    let _ = fs::remove_dir_all(&staging);
    if reused_across_build && !gv.local.is_empty() {
        let _ = fs::write(official_ver_file(g), format!("{}\n", gv.local));
    }
    if let Err(e) = write_steam_patched_state(g, &bak_dir, &m, &gv.local, &gv.server_ver) {
        emit(TaskEvent::Line(format!(
            "⚠️ 写入补丁指纹失败（不影响游戏运行）：{}",
            e
        )));
    }
    emit(TaskEvent::Line(format!(
        "✅ 已切换为{}（Steam 版）。可直接点「进入游戏」或在 Steam 中正常启动；Steam 更新游戏后重新点一次「一键汉化」即可。",
        lang_label
    )));
    Ok(())
}

fn restore_steam(g: &Path, emit: &(dyn Fn(TaskEvent) + Send + Sync)) -> Result<(), String> {
    let bak_dir = g.join(STEAM_BACKUP_DIR);
    let m = read_steam_manifest(&bak_dir.join("manifest.json")).map_err(|_| {
        "找不到英文原版备份 .poe2zh-official/manifest.json（也可以在 Steam 中右键游戏 → 属性 → 验证游戏文件的完整性来还原）"
            .to_string()
    })?;
    for rel in &m.files {
        if !file_exists(&bak_dir.join(rel)) {
            return Err(format!(
                "备份文件不完整，缺少 {}（可在 Steam 验证游戏文件完整性来还原）",
                rel
            ));
        }
    }
    emit(TaskEvent::Line("用英文原版备份还原 Steam 文件……".into()));
    for rel in &m.files {
        if rel.to_ascii_lowercase().ends_with("_.index.bin") {
            copy_file_atomic(&bak_dir.join(rel), &g.join(rel))
                .map_err(|e| format!("还原 {} 失败：{}", rel, e))?;
        }
    }
    for rel in &m.files {
        if !rel.to_ascii_lowercase().ends_with("_.index.bin") {
            copy_file_atomic(&bak_dir.join(rel), &g.join(rel))
                .map_err(|e| format!("还原 {} 失败：{}", rel, e))?;
        }
    }
    let _ = fs::remove_file(steam_patched_state_file(&bak_dir));
    Ok(())
}

pub fn run_restore_task(g: PathBuf, emit: impl Fn(TaskEvent) + Send + Sync) {
    let _lock = match acquire_lock(&g) {
        Ok(f) => f,
        Err(e) => {
            emit(TaskEvent::Line(format!("❌ {}", e)));
            emit(TaskEvent::Finished {
                done_state: String::new(),
            });
            return;
        }
    };
    let res = if game_mode(&g) == "steam" {
        restore_steam(&g, &emit).map(|_| {
            emit(TaskEvent::Line(
                "✅ 已还原为英文原版（Steam 版）。现在可以放心在 Steam 中更新或验证游戏文件。"
                    .into(),
            ));
        })
    } else {
        let off = g.join("Content.ggpk.official");
        if !file_exists(&off) {
            Err("找不到英文原版副本 Content.ggpk.official".to_string())
        } else {
            emit(TaskEvent::Line("用英文原版副本还原……".into()));
            clone_apfs(&off, &g.join("Content.ggpk")).map(|_| {
                emit(TaskEvent::Line(
                    "✅ 已还原为英文原版。现在可以正常使用官方启动器（游戏有更新时它会自动下载）。"
                        .into(),
                ));
            })
        }
    };
    match res {
        Ok(()) => {
            record_baseline(&g, "");
            emit(TaskEvent::Finished {
                done_state: "EN".to_string(),
            });
        }
        Err(e) => {
            emit(TaskEvent::Line(format!("❌ {}", e)));
            emit(TaskEvent::Finished {
                done_state: String::new(),
            });
        }
    }
}

pub fn run_update_game_task(g: PathBuf, emit: impl Fn(TaskEvent) + Send + Sync) {
    let _lock = match acquire_lock(&g) {
        Ok(f) => f,
        Err(e) => {
            emit(TaskEvent::Line(format!("❌ {}", e)));
            emit(TaskEvent::Finished {
                done_state: String::new(),
            });
            return;
        }
    };
    let res: Result<(), String> = (|| {
        let mode = game_mode(&g);
        let (st, why) = read_state(&g);
        if mode == "steam" {
            match st.as_str() {
                "ZH" | "ZHS" => restore_steam(&g, &emit)?,
                "EN" => {}
                _ => return Err(why),
            }
            emit(TaskEvent::Line("打开 Steam 下载页面……".into()));
            Command::new("/usr/bin/open")
                .arg("steam://open/downloads")
                .status()
                .map_err(|e| format!("打不开 Steam：{}", e))?;
            emit(TaskEvent::Line(
                "✅ 已打开 Steam。请在 Steam 更新完成后，回来点「一键汉化」。".into(),
            ));
            return Ok(());
        }
        match st.as_str() {
            "ZH" | "ZHS" => {
                let off = g.join("Content.ggpk.official");
                if !file_exists(&off) {
                    return Err("找不到英文原版副本 Content.ggpk.official，无法还原".into());
                }
                emit(TaskEvent::Line("先用英文原版副本还原……".into()));
                clone_apfs(&off, &g.join("Content.ggpk"))?;
            }
            "EN" => {}
            _ => return Err(why),
        }
        emit(TaskEvent::Line("打开官方启动器……".into()));
        Command::new("/usr/bin/open")
            .arg(g.join("Path of Exile 2.app"))
            .status()
            .map_err(|e| format!("打不开官方启动器：{}", e))?;
        emit(TaskEvent::Line(
            "✅ 官方启动器已打开，它会自动下载更新。下载完成后先完全退出启动器（Cmd+Q），再回来点「一键汉化」。"
                .into(),
        ));
        Ok(())
    })();
    match res {
        Ok(()) => emit(TaskEvent::Finished {
            done_state: String::new(),
        }),
        Err(e) => {
            emit(TaskEvent::Line(format!("❌ {}", e)));
            emit(TaskEvent::Finished {
                done_state: String::new(),
            });
        }
    }
}

pub fn launch_game(g: &Path) -> Result<String, String> {
    let mode = game_mode(g);
    if mode.is_empty() {
        return Err("还没有找到游戏目录".to_string());
    }
    if game_running() {
        return Err("游戏已经在运行".to_string());
    }
    let (st, _) = read_state(g);
    if mode == "steam" {
        Command::new("/usr/bin/open")
            .arg(format!("steam://rungameid/{}", STEAM_APP_ID))
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(match st.as_str() {
            "ZHS" => {
                "已通过 Steam 启动简中版（普通启动不会还原汉化；仅 Steam 更新游戏后需重新一键汉化）"
            }
            "ZH" => {
                "已通过 Steam 启动繁中版（普通启动不会还原汉化；仅 Steam 更新游戏后需重新一键汉化）"
            }
            _ => "已通过 Steam 启动游戏（英文原版）",
        }
        .to_string());
    }
    if is_localized(&st) {
        Command::new(g.join(APP_EXE))
            .arg("--nopatch")
            .current_dir(home_dir())
            .process_group(0)
            .spawn()
            .map_err(|e| e.to_string())?;
        let label = if st == "ZHS" {
            "简中版"
        } else {
            "繁中版"
        };
        Ok(format!(
            "已启动{}：等启动器显示 Connecting… 时，直接点右下角 Launch 进入游戏（不会还原汉化）",
            label
        ))
    } else {
        Command::new("/usr/bin/open")
            .arg(g.join("Path of Exile 2.app"))
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok("已启动（英文原版，官方启动器会正常更新）".to_string())
    }
}

pub fn open_folder(g: &Path) {
    if !g.as_os_str().is_empty() {
        let _ = Command::new("/usr/bin/open").arg(g).spawn();
    }
}

pub fn open_backup(g: &Path) -> Result<(), String> {
    let mode = game_mode(g);
    if mode.is_empty() {
        return Err("还没有找到游戏目录".to_string());
    }
    if mode == "steam" {
        let bak = g.join(STEAM_BACKUP_DIR);
        if !bak.is_dir() {
            return Err("尚未生成英文原版备份（首次点击「一键汉化」后会自动创建）".to_string());
        }
        Command::new("/usr/bin/open")
            .arg(&bak)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    } else {
        let bak = g.join("Content.ggpk.official");
        if !file_exists(&bak) {
            return Err("尚未生成英文原版备份（首次点击「一键汉化」后会自动创建）".to_string());
        }
        Command::new("/usr/bin/open")
            .args(["-R", &bak.to_string_lossy()])
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub fn open_prefs_dir(g: &Path) -> Result<(), String> {
    if !valid_game(g) {
        return Err("还没有找到游戏目录".to_string());
    }
    let dir = crate::ini::game_ini_path(g)
        .parent()
        .map(Path::to_path_buf)
        .ok_or("找不到 Preferences 目录")?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Command::new("/usr/bin/open")
        .arg(&dir)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn open_quick_link(id: &str) -> Result<(), String> {
    let url = match id {
        "trade" => "https://www.pathofexile.com/trade2",
        "poe2db" => "https://poe2db.tw/cn/",
        "filterblade" => "https://www.filterblade.xyz/?game=Poe2",
        "maxroll" => "https://maxroll.gg/poe2",
        _ => return Err(format!("未知快捷链接：{}", id)),
    };
    Command::new("/usr/bin/open")
        .arg(url)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn open_url_raw(url: &str) -> Result<(), String> {
    Command::new("/usr/bin/open")
        .arg(url)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}
