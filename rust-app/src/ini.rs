use crate::backend::{copy_file_atomic, file_exists, game_mode, game_running, valid_game};
use crate::config::home_dir;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub type IniMap = BTreeMap<String, BTreeMap<String, String>>;

#[derive(Debug, Clone, Default)]
pub struct GameIniInfo {
    pub exists: bool,
    pub path: String,
    pub has_backup: bool,
    pub width: String,
    pub height: String,
    pub upscale: String,
    pub upscale_quality: String,
    pub screenspace: String,
    pub tex_filter: String,
    pub chat_font: String,
    pub eng_items: bool,
    pub eng_skills: bool,
    pub perf_compact: bool,
    pub map_clear: bool,
    pub map_geo_alpha: String,
    pub map_walk_alpha: String,
    pub qol_enhanced: bool,
    pub mini_life_bar: bool,
    pub life_levels: bool,
    pub always_sockets: bool,
    pub aura_icons: bool,
    pub mute_bg: bool,
    pub triple_buf: bool,
    pub running: bool,
}

pub fn game_ini_path(g: &Path) -> PathBuf {
    if g.as_os_str().is_empty() {
        return PathBuf::new();
    }
    let p = g.join("Preferences/poe2_production_Config.ini");
    if file_exists(&p) {
        return p;
    }
    let alt = home_dir()
        .join("Library/Application Support/Path of Exile 2/Preferences/poe2_production_Config.ini");
    if game_mode(g) == "standalone" && file_exists(&alt) {
        return alt;
    }
    p
}

pub fn ini_backup_path(ini: &Path) -> PathBuf {
    PathBuf::from(format!("{}.poe2zh.bak", ini.to_string_lossy()))
}

pub fn parse_ini_map(raw: &str) -> IniMap {
    let mut res: IniMap = BTreeMap::new();
    let mut sec = String::new();
    for line in raw.replace("\r\n", "\n").split('\n') {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') && t.len() > 2 {
            sec = t[1..t.len() - 1].to_string();
            res.entry(sec.clone()).or_default();
            continue;
        }
        if !sec.is_empty() {
            if let Some(idx) = line.find('=') {
                if idx > 0 {
                    let k = line[..idx].trim().to_string();
                    let v = line[idx + 1..].trim().to_string();
                    res.entry(sec.clone()).or_default().insert(k, v);
                }
            }
        }
    }
    res
}

pub fn update_ini_values(raw: &str, updates: &IniMap) -> String {
    let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing = raw.ends_with('\n');
    let normalized = raw.replace("\r\n", "\n");
    let mut lines: Vec<&str> = normalized.split('\n').collect();
    if trailing && lines.last() == Some(&"") {
        lines.pop();
    }

    let mut written: BTreeMap<String, BTreeMap<String, bool>> = BTreeMap::new();
    for (sec, kv) in updates {
        let mut inner = BTreeMap::new();
        for k in kv.keys() {
            inner.insert(k.clone(), false);
        }
        written.insert(sec.clone(), inner);
    }

    let flush_missing =
        |out: &mut Vec<String>,
         sec: &str,
         written: &mut BTreeMap<String, BTreeMap<String, bool>>| {
            let Some(kv) = updates.get(sec) else { return };
            let Some(done_map) = written.get_mut(sec) else {
                return;
            };
            let mut missing: Vec<&String> = kv
                .keys()
                .filter(|k| !done_map.get(*k).copied().unwrap_or(false))
                .collect();
            missing.sort();
            for k in missing {
                out.push(format!("{}={}", k, kv[k]));
                done_map.insert(k.clone(), true);
            }
        };

    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 8);
    let mut cur_sec = String::new();
    for line in lines {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') && t.len() > 2 {
            if !cur_sec.is_empty() {
                flush_missing(&mut out, &cur_sec, &mut written);
            }
            cur_sec = t[1..t.len() - 1].to_string();
            out.push(line.to_string());
            continue;
        }
        if !cur_sec.is_empty() {
            if let Some(kv) = updates.get(&cur_sec) {
                if let Some(idx) = line.find('=') {
                    if idx > 0 {
                        let k = line[..idx].trim();
                        if let Some(nv) = kv.get(k) {
                            out.push(format!("{}={}", k, nv));
                            if let Some(done_map) = written.get_mut(&cur_sec) {
                                done_map.insert(k.to_string(), true);
                            }
                            continue;
                        }
                    }
                }
            }
        }
        out.push(line.to_string());
    }
    if !cur_sec.is_empty() {
        flush_missing(&mut out, &cur_sec, &mut written);
    }

    let secs: Vec<String> = updates.keys().cloned().collect();
    for sec in secs {
        let need = written
            .get(&sec)
            .map(|m| m.values().any(|done| !*done))
            .unwrap_or(false);
        if need {
            out.push(format!("[{}]", sec));
            flush_missing(&mut out, &sec, &mut written);
        }
    }
    let mut res = out.join(nl);
    if trailing {
        res.push_str(nl);
    }
    res
}

fn ini_get<'a>(m: &'a IniMap, sec: &str, key: &str) -> &'a str {
    m.get(sec)
        .and_then(|s| s.get(key))
        .map(|s| s.as_str())
        .unwrap_or("")
}

/// Checks `minimap_walkability_alpha` ("地图透明度") only.
/// >= 0.9 means high-contrast walkable outlines are enabled.
pub fn map_clear_from_ini(m: &IniMap) -> bool {
    ini_get(m, "UI", "minimap_walkability_alpha")
        .parse::<f64>()
        .map(|v| v.is_finite() && v >= 0.9)
        .unwrap_or(false)
}

pub fn parse_alpha_value(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("地图透明度/地形透明度不能为空（请输入 0 到 1 之间的数字）".to_string());
    }
    let v: f64 = s
        .parse()
        .map_err(|_| format!("无效数值 {:?}：请输入 0 到 1 之间的数字", raw))?;
    if !v.is_finite() || !(0.0..=1.0).contains(&v) {
        return Err(format!("无效数值 {:?}：请输入 0 到 1 之间的数字", raw));
    }
    // Format compactly without trailing zeros (e.g. 1.0 -> "1", 0.15 -> "0.15")
    if v == 0.0 {
        return Ok("0".to_string());
    }
    let formatted = format!("{}", v);
    Ok(formatted)
}

pub fn get_game_ini(g: &Path) -> GameIniInfo {
    let p = game_ini_path(g);
    let mut info = GameIniInfo {
        path: p.to_string_lossy().to_string(),
        running: game_running(),
        ..Default::default()
    };
    if p.as_os_str().is_empty() || !file_exists(&p) {
        return info;
    }
    info.exists = true;
    info.has_backup = file_exists(&ini_backup_path(&p));
    let Ok(raw) = fs::read_to_string(&p) else {
        return info;
    };
    let m = parse_ini_map(&raw);
    info.width = ini_get(&m, "DISPLAY", "resolution_width").to_string();
    info.height = ini_get(&m, "DISPLAY", "resolution_height").to_string();
    info.upscale = ini_get(&m, "DISPLAY", "upscale").to_string();
    info.upscale_quality = ini_get(&m, "DISPLAY", "upscale_quality").to_string();
    info.screenspace = ini_get(&m, "DISPLAY", "screenspace_effects").to_string();
    info.tex_filter = ini_get(&m, "DISPLAY", "texture_filtering").to_string();
    info.chat_font = ini_get(&m, "UI", "chat_box_font_size").to_string();
    info.eng_items = ini_get(&m, "UI", "show_english_item_names").eq_ignore_ascii_case("true");
    info.eng_skills = ini_get(&m, "UI", "show_english_skill_names").eq_ignore_ascii_case("true");
    info.perf_compact =
        ini_get(&m, "UI", "performance_metrics_graph_mode").eq_ignore_ascii_case("single");
    info.map_geo_alpha = ini_get(&m, "UI", "minimap_geometry_alpha").to_string();
    info.map_walk_alpha = ini_get(&m, "UI", "minimap_walkability_alpha").to_string();
    info.map_clear = map_clear_from_ini(&m);
    info.mini_life_bar =
        ini_get(&m, "UI", "show_player_mini_life_bar").eq_ignore_ascii_case("true");
    info.life_levels = ini_get(&m, "UI", "show_life_levels").eq_ignore_ascii_case("true");
    info.always_sockets = ini_get(&m, "UI", "always_show_sockets").eq_ignore_ascii_case("true");
    info.aura_icons = ini_get(&m, "UI", "show_aura_icons").eq_ignore_ascii_case("true");
    info.mute_bg = ini_get(&m, "SOUND", "mute_in_background").eq_ignore_ascii_case("true");
    info.triple_buf = !ini_get(&m, "DISPLAY", "triple_buffering").eq_ignore_ascii_case("false");
    info.qol_enhanced = info.mini_life_bar
        && info.life_levels
        && info.always_sockets
        && info.aura_icons
        && info.mute_bg;
    info
}

pub fn edit_game_ini<F>(g: &Path, f: F) -> Result<String, String>
where
    F: FnOnce(&str) -> Result<(String, String), String>,
{
    if !valid_game(g) {
        return Err("还没有找到游戏目录".to_string());
    }
    if game_running() {
        return Err("请先完全退出游戏（Cmd+Q）再修改配置，否则游戏退出时会覆盖".to_string());
    }
    let p = game_ini_path(g);
    if !file_exists(&p) {
        return Err("找不到 poe2_production_Config.ini（请先启动过一次游戏）".to_string());
    }
    let bak = ini_backup_path(&p);
    if !file_exists(&bak) {
        copy_file_atomic(&p, &bak).map_err(|e| format!("备份原配置失败：{}", e))?;
    }
    let raw = fs::read_to_string(&p).map_err(|e| e.to_string())?;
    let (next, msg) = f(&raw)?;
    let tmp = PathBuf::from(format!("{}.poe2zh.tmp", p.to_string_lossy()));
    fs::write(&tmp, next.as_bytes()).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &p).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })?;
    Ok(msg)
}

fn make_map(entries: &[(&str, &[(&str, &str)])]) -> IniMap {
    let mut m = IniMap::new();
    for (sec, kvs) in entries {
        let mut inner = BTreeMap::new();
        for (k, v) in *kvs {
            inner.insert((*k).to_string(), (*v).to_string());
        }
        m.insert((*sec).to_string(), inner);
    }
    m
}

pub fn ini_preset_updates(preset: &str) -> Result<(IniMap, &'static str), String> {
    match preset {
        "m4perf" => Ok((
            make_map(&[
                (
                    "DISPLAY",
                    &[
                        ("resolution_width", "1920"),
                        ("resolution_height", "1080"),
                        ("upscale", "MetalFX"),
                        ("upscale_quality", "Quality"),
                        ("screenspace_effects", "0"),
                        ("screenspace_effects_resolution", "0"),
                        ("texture_filtering", "8"),
                        ("texture_quality", "TextureQualityMedium"),
                        ("shadow_type", "Low"),
                        ("global_illumination_detail", "0"),
                        ("light_quality", "0"),
                        ("water_detail", "0"),
                        ("use_dynamic_particle_culling2", "true"),
                        ("use_dynamic_resolution", "true"),
                        ("dynamic_resolution_fps", "60"),
                        ("framerate_limit", "60"),
                        ("framerate_limit_enabled", "true"),
                        ("background_framerate_limit", "30"),
                        ("background_framerate_limit_enabled", "true"),
                        ("screen_shake_v2", "false"),
                        ("camera_zrotation", "false"),
                        ("bloom_strength", "0.25"),
                        ("triple_buffering", "true"),
                    ],
                ),
                (
                    "SOUND",
                    &[
                        ("channel_count", "low"),
                        ("reverb_enabled2", "false"),
                        ("mute_in_background", "true"),
                    ],
                ),
                (
                    "UI",
                    &[
                        ("reduce_user_interface_animations", "true"),
                        ("hide_all_filtered_ground_items", "true"),
                        ("mouse_cursor_size", "1.5"),
                        ("default_mouse_cursor", "ContrastPinkArmour"),
                        ("pulse_player_life_when_low", "true"),
                        ("show_clock", "true"),
                    ],
                ),
                ("GENERAL", &[("engine_multithreading_mode", "enabled")]),
            ]),
            "M4 保帧优化（1080p + MetalFX Quality + 关全局光照/低阴影 + 动态分辨率保 60 + 低声音通道/关混响 + 关震屏 + 过滤物品隐藏/大号粉色光标/低血闪烁/时钟）",
        )),
        "fps60" => Ok((
            make_map(&[(
                "DISPLAY",
                &[
                    ("resolution_width", "1920"),
                    ("resolution_height", "1080"),
                    ("upscale", "MetalFX"),
                    ("upscale_quality", "Quality"),
                    ("screenspace_effects", "0"),
                    ("texture_filtering", "4"),
                ],
            )]),
            "保 60 帧（1920×1080 + MetalFX Quality + 关闭屏幕空间特效）",
        )),
        "sharp2k" => Ok((
            make_map(&[(
                "DISPLAY",
                &[
                    ("resolution_width", "2560"),
                    ("resolution_height", "1440"),
                    ("upscale", "MetalFX"),
                    ("upscale_quality", "Balanced"),
                    ("screenspace_effects", "0"),
                    ("texture_filtering", "4"),
                ],
            )]),
            "清晰 2K（2560×1440 + MetalFX Balanced + 关闭屏幕空间特效）",
        )),
        _ => Err(format!("未知预设：{}", preset)),
    }
}

pub fn apply_ini_preset(g: &Path, preset: &str) -> Result<String, String> {
    if preset == "restore" {
        if !valid_game(g) {
            return Err("还没有找到游戏目录".to_string());
        }
        if game_running() {
            return Err("请先完全退出游戏（Cmd+Q）再恢复配置".to_string());
        }
        let p = game_ini_path(g);
        let bak = ini_backup_path(&p);
        if !file_exists(&bak) {
            return Err("尚未创建 .poe2zh.bak 备份".to_string());
        }
        copy_file_atomic(&bak, &p)?;
        return Ok("✅ 已恢复 poe2_production_Config.ini 到初次修改前的备份。".to_string());
    }
    let (updates, label) = ini_preset_updates(preset)?;
    edit_game_ini(g, |raw| {
        Ok((
            update_ini_values(raw, &updates),
            format!("✅ 已应用画面预设：{}", label),
        ))
    })
}

pub fn set_bilingual(g: &Path, items: bool, skills: bool) -> Result<String, String> {
    let b = |v: bool| if v { "true" } else { "false" };
    let updates = make_map(&[(
        "UI",
        &[
            ("show_english_item_names", b(items)),
            ("show_english_skill_names", b(skills)),
        ],
    )]);
    edit_game_ini(g, |raw| {
        Ok((
            update_ini_values(raw, &updates),
            format!(
                "✅ 已更新双语显示：物品英文={}，技能英文={}（重启游戏生效）",
                items, skills
            ),
        ))
    })
}

pub fn set_perf_overlay(g: &Path, compact: bool) -> Result<String, String> {
    let (mode, bars, label) = if compact {
        ("single", "false", "精简模式（single）")
    } else {
        ("all", "true", "完整图表（all）")
    };
    let updates = make_map(&[(
        "UI",
        &[
            ("performance_metrics_graph_mode", mode),
            ("performance_metrics_bars", bars),
        ],
    )]);
    edit_game_ini(g, |raw| {
        Ok((
            update_ini_values(raw, &updates),
            format!(
                "✅ 已切换 F1 性能面板样式：{}（重启游戏生效，按 F1 唤出）",
                label
            ),
        ))
    })
}

pub fn set_map_alpha(g: &Path, geo_raw: &str, walk_raw: &str) -> Result<String, String> {
    let geo = parse_alpha_value(geo_raw).map_err(|e| format!("地形透明度设置无效：{}", e))?;
    let walk = parse_alpha_value(walk_raw).map_err(|e| format!("地图透明度设置无效：{}", e))?;
    let updates = make_map(&[(
        "UI",
        &[
            ("minimap_geometry_alpha", geo.as_str()),
            ("minimap_walkability_alpha", walk.as_str()),
        ],
    )]);
    edit_game_ini(g, |raw| {
        Ok((
            update_ini_values(raw, &updates),
            format!(
                "✅ 已更新 Tab 地图参数：地形透明度 {} / 地图透明度 {}（重启游戏生效）",
                geo, walk
            ),
        ))
    })
}

pub fn set_map_clear(g: &Path, clear: bool) -> Result<String, String> {
    let (geo, walk, label) = if clear {
        ("0.15", "1", "高对比边界（地形 0.15 / 地图 1）")
    } else {
        ("0.55", "0.55", "默认（地形 0.55 / 地图 0.55）")
    };
    let updates = make_map(&[(
        "UI",
        &[
            ("minimap_geometry_alpha", geo),
            ("minimap_walkability_alpha", walk),
        ],
    )]);
    edit_game_ini(g, |raw| {
        Ok((
            update_ini_values(raw, &updates),
            format!("✅ 已更新 Tab 地图透明度：{}（重启游戏生效）", label),
        ))
    })
}

pub fn set_ini_toggle(g: &Path, id: &str, on: bool) -> Result<String, String> {
    let (sec, key, label) = match id {
        "miniLifeBar" => ("UI", "show_player_mini_life_bar", "头顶血蓝条"),
        "lifeLevels" => ("UI", "show_life_levels", "血球数值"),
        "alwaysSockets" => ("UI", "always_show_sockets", "常驻插槽"),
        "auraIcons" => ("UI", "show_aura_icons", "光环图标"),
        "muteBg" => ("SOUND", "mute_in_background", "切后台静音"),
        "tripleBuf" => ("DISPLAY", "triple_buffering", "三重缓冲"),
        _ => return Err(format!("不支持的配置开关：{}", id)),
    };
    let (v, state) = if on {
        ("true", "开启")
    } else {
        ("false", "关闭")
    };
    let updates = make_map(&[(sec, &[(key, v)])]);
    edit_game_ini(g, |raw| {
        Ok((
            update_ini_values(raw, &updates),
            format!("✅ 已{}：{}（重启游戏生效）", state, label),
        ))
    })
}

pub fn set_qol_enhanced(g: &Path, on: bool) -> Result<String, String> {
    let (v, label) = if on {
        (
            "true",
            "已应用推荐配置（头顶血蓝条 / 血球数值 / 常驻插槽 / 光环图标 / 切后台静音 / 三重缓冲=开）",
        )
    } else {
        ("false", "已关闭（5 项已还原，三重缓冲保持默认开启）")
    };
    let mut updates = make_map(&[
        (
            "UI",
            &[
                ("show_player_mini_life_bar", v),
                ("show_life_levels", v),
                ("always_show_sockets", v),
                ("show_aura_icons", v),
            ],
        ),
        ("SOUND", &[("mute_in_background", v)]),
    ]);
    if on {
        updates
            .entry("DISPLAY".to_string())
            .or_default()
            .insert("triple_buffering".to_string(), "true".to_string());
    }
    edit_game_ini(g, |raw| {
        Ok((
            update_ini_values(raw, &updates),
            format!("✅ 战斗与刷图体验增强：{}（重启游戏生效）", label),
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_alpha_bounds() {
        assert_eq!(parse_alpha_value("0.15").unwrap(), "0.15");
        assert_eq!(parse_alpha_value("1").unwrap(), "1");
        assert_eq!(parse_alpha_value("1.0").unwrap(), "1");
        assert_eq!(parse_alpha_value("0").unwrap(), "0");
        assert!(parse_alpha_value("").is_err());
        assert!(parse_alpha_value("-0.1").is_err());
        assert!(parse_alpha_value("1.2").is_err());
        assert!(parse_alpha_value("NaN").is_err());
        assert!(parse_alpha_value("abc").is_err());
    }

    #[test]
    fn map_clear_checks_walkability_alpha_only() {
        let m_on =
            parse_ini_map("[UI]\nminimap_geometry_alpha=0.15\nminimap_walkability_alpha=1\n");
        assert!(map_clear_from_ini(&m_on));

        let m_off =
            parse_ini_map("[UI]\nminimap_geometry_alpha=1\nminimap_walkability_alpha=0.15\n");
        assert!(!map_clear_from_ini(&m_off));

        let m_default =
            parse_ini_map("[UI]\nminimap_geometry_alpha=0.55\nminimap_walkability_alpha=0.55\n");
        assert!(!map_clear_from_ini(&m_default));
    }

    #[test]
    fn update_ini_preserves_order_and_appends_missing() {
        let raw = "[DISPLAY]\nresolution_width=2560\n[UI]\nshow_clock=false\n";
        let updates = make_map(&[
            (
                "UI",
                &[
                    ("minimap_geometry_alpha", "0.15"),
                    ("minimap_walkability_alpha", "1"),
                ],
            ),
            ("SOUND", &[("mute_in_background", "true")]),
        ]);
        let next = update_ini_values(raw, &updates);
        let parsed = parse_ini_map(&next);
        assert_eq!(ini_get(&parsed, "DISPLAY", "resolution_width"), "2560");
        assert_eq!(ini_get(&parsed, "UI", "show_clock"), "false");
        assert_eq!(ini_get(&parsed, "UI", "minimap_geometry_alpha"), "0.15");
        assert_eq!(ini_get(&parsed, "UI", "minimap_walkability_alpha"), "1");
        assert_eq!(ini_get(&parsed, "SOUND", "mute_in_background"), "true");
        assert!(next.ends_with('\n'));
    }

    #[test]
    fn m4perf_enables_triple_buffering_by_default() {
        let (updates, _) = ini_preset_updates("m4perf").unwrap();
        assert_eq!(ini_get(&updates, "DISPLAY", "triple_buffering"), "true");
    }
}
