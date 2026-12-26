use crate::backend::{game_running, read_tail_bytes, valid_game};
use regex::Regex;
use serde::Deserialize;
use std::path::Path;
use std::sync::OnceLock;

const CAMPAIGN_JSON: &str = include_str!("../../app/web/campaign.json");

#[derive(Debug, Clone, Deserialize)]
pub struct CampaignData {
    #[serde(default)]
    pub acts: Vec<ActData>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ActData {
    pub act: u32,
    pub title: String,
    #[serde(default)]
    pub range: String,
    #[serde(default)]
    pub zones: Vec<ZoneData>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ZoneData {
    pub id: String,
    pub zh: String,
    #[serde(default)]
    pub lvl: String,
    #[serde(default)]
    pub town: bool,
    #[serde(default)]
    pub wp: bool,
    #[serde(default)]
    pub steps: Vec<StepData>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StepData {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub opt: bool,
    #[serde(default)]
    pub tags: Vec<StepTag>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StepTag {
    pub k: String,
    pub t: String,
}

#[derive(Debug, Clone, Default)]
pub struct ZoneInfo {
    pub found: bool,
    pub area_id: String,
    pub name: String,
    pub level: String,
    pub time: String,
    pub running: bool,
    pub error: String,
}

pub fn load_campaign_data() -> CampaignData {
    serde_json::from_str(CAMPAIGN_JSON).unwrap_or(CampaignData { acts: Vec::new() })
}

fn scan_client_tail(
    tail: &str,
) -> Option<(
    Option<(usize, String, String, String)>,
    Option<(usize, String, String)>,
)> {
    static RE_GEN: OnceLock<Regex> = OnceLock::new();
    static RE_LOAD: OnceLock<Regex> = OnceLock::new();
    let re_gen = RE_GEN.get_or_init(|| {
        Regex::new(
            r#"^(\d{4}/\d{2}/\d{2} \d{2}:\d{2}:\d{2}) .*Generating level (\d+) area "([^"]+)""#,
        )
        .unwrap()
    });
    let re_load = RE_LOAD.get_or_init(|| {
        Regex::new(r#"^(\d{4}/\d{2}/\d{2} \d{2}:\d{2}:\d{2}) .*\[LOADING SCREEN\] \(([^)]+)\)"#)
            .unwrap()
    });

    let mut last_gen: Option<(usize, String, String, String)> = None;
    let mut last_load: Option<(usize, String, String)> = None;
    for (i, raw) in tail.split('\n').enumerate() {
        let ln = raw.trim();
        if let Some(c) = re_gen.captures(ln) {
            last_gen = Some((i, c[1].to_string(), c[2].to_string(), c[3].to_string()));
        } else if let Some(c) = re_load.captures(ln) {
            last_load = Some((i, c[1].to_string(), c[2].to_string()));
        }
    }
    if last_gen.is_none() && last_load.is_none() {
        None
    } else {
        Some((last_gen, last_load))
    }
}

/// Strictly read-only tail parse of Cache/Logs/Client.txt.
pub fn get_current_zone(g: &Path) -> ZoneInfo {
    let mut zi = ZoneInfo {
        running: game_running(),
        ..Default::default()
    };
    if !valid_game(g) {
        zi.error = "还没有找到游戏目录".to_string();
        return zi;
    }
    let log = g.join("Cache/Logs/Client.txt");
    let tail = match read_tail_bytes(&log, 96 << 10) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            zi.error = "未找到 Client.txt（请先进入游戏一次）".to_string();
            return zi;
        }
        Err(e) => {
            zi.error = e.to_string();
            return zi;
        }
    };
    let mut parsed = scan_client_tail(&tail);
    if parsed.is_none() {
        if let Ok(larger) = read_tail_bytes(&log, 512 << 10) {
            parsed = scan_client_tail(&larger);
        }
    }
    let Some((last_gen, last_load)) = parsed else {
        return zi;
    };
    zi.found = true;
    let gen_idx = last_gen.as_ref().map(|x| x.0);
    if let Some((_, t, lvl, id)) = last_gen {
        zi.time = t;
        zi.level = lvl;
        zi.area_id = id;
    }
    if let Some((li, lt, name)) = last_load {
        if gen_idx.map(|gi| li >= gi).unwrap_or(true) {
            zi.name = name;
            zi.time = lt;
        }
    }
    zi
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_campaign_json_parses_all_acts() {
        let data = load_campaign_data();
        assert_eq!(data.acts.len(), 6);
        assert!(data.acts[0].zones.iter().any(|z| z.id == "G1_12"));
    }

    #[test]
    fn scan_client_tail_prefers_latest_entries() {
        let sample = r#"
2026/12/25 10:00:00 123 [INFO Client 1] Generating level 12 area "G1_12" with seed 1
2026/12/25 10:00:02 124 [INFO Client 1] [LOADING SCREEN] (弗雷索恩)
"#;
        let (g, l) = scan_client_tail(sample).unwrap();
        assert_eq!(g.unwrap().3, "G1_12");
        assert_eq!(l.unwrap().2, "弗雷索恩");
    }
}
