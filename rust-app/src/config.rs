use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPO: &str = "summer19940609/POE2-macOS-Chinese-helper";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PatchOpts {
    pub font_bold: bool,
    pub quest_font: String,
    pub mark_main_quests: bool,
    pub glossary: bool,
    #[serde(default = "default_crash_on")]
    pub crash_compat: bool,
}

impl Default for PatchOpts {
    fn default() -> Self {
        Self {
            font_bold: false,
            quest_font: "large".to_string(),
            mark_main_quests: true,
            glossary: false,
            crash_compat: true,
        }
    }
}

fn default_crash_on() -> bool {
    true
}

pub fn normalize_patch_opts(mut o: PatchOpts) -> PatchOpts {
    match o.quest_font.as_str() {
        "std" | "large" | "xl" => {}
        _ => o.quest_font = "large".to_string(),
    }
    o
}

pub fn patch_opts_args(o: &PatchOpts, sc: bool) -> Vec<String> {
    if !sc {
        return Vec::new();
    }
    let o = normalize_patch_opts(o.clone());
    let mut args = vec!["--sc".to_string(), "--quest-font".to_string(), o.quest_font];
    if o.font_bold {
        args.push("--font-bold".to_string());
    }
    if !o.mark_main_quests {
        args.push("--no-mark-main-quests".to_string());
    }
    if o.glossary {
        args.push("--poe2-glossary".to_string());
    }
    args
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppConfig {
    #[serde(rename = "Path", default)]
    pub path: String,
    #[serde(rename = "Opts", default)]
    pub opts: PatchOpts,
    #[serde(rename = "LastLang", default, skip_serializing_if = "String::is_empty")]
    pub last_lang: String,
    #[serde(
        rename = "LastBuild",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub last_build: String,
    #[serde(
        rename = "LastIndexSig",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub last_index_sig: String,
    #[serde(
        rename = "LastLocalizedAt",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub last_localized_at: String,
    #[serde(
        rename = "NSFilterTag",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub ns_filter_tag: String,
    #[serde(
        rename = "NSFilterDate",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub ns_filter_date: String,
    #[serde(
        rename = "NSFilterTier",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub ns_filter_tier: String,
    #[serde(
        rename = "NSRemoteTag",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub ns_remote_tag: String,
    #[serde(
        rename = "NSRemoteDate",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub ns_remote_date: String,
    #[serde(
        rename = "NSRemoteChecked",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub ns_remote_checked: String,
    #[serde(rename = "MarkerSize", default = "default_marker_on")]
    pub marker_size: bool,
}

fn default_marker_on() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GameVerCache {
    pub ver: String,
    /// RFC3339 timestamp string matching Go's time.Time JSON serialization.
    #[serde(default)]
    pub mod_time: Option<String>,
    /// Legacy Go field name `"mod"` kept for cross-compatibility with Go app.
    #[serde(rename = "mod", default, skip_serializing_if = "Option::is_none")]
    pub go_mod: Option<String>,
    #[serde(default)]
    pub at: Option<String>,
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn app_support_dir() -> PathBuf {
    home_dir().join("Library/Application Support/PoE2-zh-helper")
}

pub fn cfg_file() -> PathBuf {
    app_support_dir().join("config.json")
}

pub fn game_ver_cache_file() -> PathBuf {
    app_support_dir().join("gamever_cache.json")
}

pub fn campaign_progress_file() -> PathBuf {
    app_support_dir().join("campaign_progress.json")
}

pub fn log_path() -> PathBuf {
    home_dir().join("Library/Logs/PoE2-zh-helper/最近一次汉化.log")
}

pub fn load_app_config() -> AppConfig {
    let Ok(bytes) = fs::read(cfg_file()) else {
        let mut cfg = AppConfig::default();
        cfg.marker_size = true;
        return cfg;
    };
    let Ok(raw) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        let mut cfg = AppConfig::default();
        cfg.marker_size = true;
        return cfg;
    };
    let has_opts = raw.get("Opts").is_some();
    let mut cfg: AppConfig = serde_json::from_value(raw).unwrap_or_default();
    if !has_opts {
        cfg.opts = PatchOpts::default();
    } else {
        cfg.opts = normalize_patch_opts(cfg.opts);
    }
    cfg
}

pub fn save_app_config(cfg: &AppConfig) -> Result<(), String> {
    let mut c = cfg.clone();
    c.opts = normalize_patch_opts(c.opts);
    let path = cfg_file();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut json = serde_json::to_string_pretty(&c).map_err(|e| e.to_string())?;
    json.push('\n');
    write_atomic(&path, json.as_bytes())
}

pub fn load_game_ver_cache() -> (String, Option<String>, Option<String>) {
    let Ok(bytes) = fs::read(game_ver_cache_file()) else {
        return (String::new(), None, None);
    };
    let Ok(c) = serde_json::from_slice::<GameVerCache>(&bytes) else {
        return (String::new(), None, None);
    };
    if c.ver.is_empty() {
        return (String::new(), None, None);
    }
    let mod_s = c.go_mod.or(c.mod_time).filter(|s| !s.starts_with("0001-"));
    let at_s = c.at.filter(|s| !s.starts_with("0001-"));
    (c.ver, mod_s, at_s)
}

pub fn save_game_ver_cache(ver: &str, mod_rfc3339: Option<&str>, at_rfc3339: &str) {
    if ver.is_empty() {
        return;
    }
    let path = game_ver_cache_file();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let payload = serde_json::json!({
        "ver": ver,
        "mod": mod_rfc3339.unwrap_or("0001-01-01T00:00:00Z"),
        "at": at_rfc3339,
    });
    if let Ok(bytes) = serde_json::to_vec(&payload) {
        let _ = write_atomic(&path, &bytes);
    }
}

pub fn load_campaign_done() -> HashSet<String> {
    let Ok(bytes) = fs::read(campaign_progress_file()) else {
        return HashSet::new();
    };
    serde_json::from_slice::<HashSet<String>>(&bytes).unwrap_or_default()
}

pub fn save_campaign_done(done: &HashSet<String>) {
    let path = campaign_progress_file();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut vec: Vec<&String> = done.iter().collect();
    vec.sort();
    if let Ok(bytes) = serde_json::to_vec_pretty(&vec) {
        let _ = write_atomic(&path, &bytes);
    }
}

pub fn write_atomic(dst: &Path, data: &[u8]) -> Result<(), String> {
    let tmp = dst.with_extension(format!(
        "{}.poe2zh.tmp",
        dst.extension().and_then(|s| s.to_str()).unwrap_or("tmp")
    ));
    fs::write(&tmp, data).map_err(|e| e.to_string())?;
    fs::rename(&tmp, dst).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_opts_args_respect_sc_and_flags() {
        let o = PatchOpts {
            font_bold: true,
            quest_font: "xl".to_string(),
            mark_main_quests: false,
            glossary: true,
            crash_compat: true,
        };
        assert!(patch_opts_args(&o, false).is_empty());
        assert_eq!(
            patch_opts_args(&o, true),
            vec![
                "--sc",
                "--quest-font",
                "xl",
                "--font-bold",
                "--no-mark-main-quests",
                "--poe2-glossary",
            ]
        );
    }

    #[test]
    fn normalize_unknown_font_to_large() {
        let o = normalize_patch_opts(PatchOpts {
            quest_font: "huge".to_string(),
            ..Default::default()
        });
        assert_eq!(o.quest_font, "large");
    }
}
