use crate::backend::{
    self, build_app_info, detect_game, diagnose_logs, game_ver_cached, game_ver_refresh,
    is_localized, launch_game, open_backup, open_folder, open_prefs_dir, open_quick_link,
    preflight_checks, read_state, run_localize_task, run_restore_task, run_update_game_task,
    save_game_path, valid_game, verify_backup, watch_status, AppInfo, GameVer, TaskEvent,
    WatchStatus,
};
use crate::campaign::{get_current_zone, load_campaign_data, CampaignData, ZoneInfo};
use crate::config::{
    load_app_config, load_campaign_done, save_app_config, save_campaign_done, PatchOpts,
    APP_VERSION,
};
use crate::filters::{
    delete_filter, download_neversink, import_filter_from_path, list_filters, neversink_version,
    open_filters_dir, translate_filter, FilterItem, NeverSinkVersionInfo, NS_TIERS,
};
use crate::ini::{
    apply_ini_preset, get_game_ini, set_bilingual, set_ini_toggle, set_map_alpha, set_map_clear,
    set_perf_overlay, set_qol_enhanced, GameIniInfo,
};
use crate::updater::{check_update, open_repo_url, UpdateInfo};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId,
    FontTweak, Frame, Id, Layout, Margin, Popup, Pos2, Rect, Response, RichText, ScrollArea, Sense,
    Stroke, StrokeKind, Ui, Vec2,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

// Unified pale blue-white palette matching v1.0.51+
const BG_APP: Color32 = Color32::from_rgb(0xf3, 0xf7, 0xfc);
const BG_CARD: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);
const BG_SOFT: Color32 = Color32::from_rgb(0xf4, 0xf8, 0xfd);
const BG_TINT: Color32 = Color32::from_rgb(0xea, 0xf2, 0xfc);
const BORDER: Color32 = Color32::from_rgb(0xdf, 0xea, 0xf6);
const BORDER_STRONG: Color32 = Color32::from_rgb(0xc6, 0xd8, 0xee);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(0x0f, 0x17, 0x2a);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(0x47, 0x55, 0x69);
const TEXT_MUTED: Color32 = Color32::from_rgb(0x64, 0x74, 0x8b);
const BLUE: Color32 = Color32::from_rgb(0x25, 0x63, 0xeb);
const BLUE_HOVER: Color32 = Color32::from_rgb(0x1d, 0x4e, 0xd8);
const BLUE_SOFT: Color32 = Color32::from_rgb(0xe8, 0xf1, 0xff);
const GREEN: Color32 = Color32::from_rgb(0x16, 0xa3, 0x4a);
const GREEN_BG: Color32 = Color32::from_rgb(0xdc, 0xfc, 0xe7);
const GREEN_TEXT: Color32 = Color32::from_rgb(0x15, 0x80, 0x3d);
const AMBER: Color32 = Color32::from_rgb(0xb4, 0x53, 0x09);
const AMBER_BG: Color32 = Color32::from_rgb(0xfe, 0xf3, 0xc7);
const AMBER_BORDER: Color32 = Color32::from_rgb(0xfd, 0xe6, 0x8a);
const RED: Color32 = Color32::from_rgb(0xdc, 0x26, 0x26);
const TOGGLE_OFF: Color32 = Color32::from_rgb(0xcb, 0xd5, 0xe1);

#[inline]
fn font_medium() -> FontFamily {
    FontFamily::Name("medium".into())
}

#[inline]
fn font_semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Dashboard,
    Filters,
    Campaign,
}

#[derive(Debug, Clone, Copy)]
enum IconKind {
    Refresh,
    Download,
    Help,
    Diag,
    Cancel,
    Copy,
    Expand,
    Collapse,
}

enum UiEvent {
    InfoLoaded {
        info: AppInfo,
        ini: GameIniInfo,
        filters: Vec<FilterItem>,
        zone: ZoneInfo,
        watch: WatchStatus,
        cached_gv: GameVer,
    },
    StateRefreshed {
        info: AppInfo,
        watch: WatchStatus,
    },
    GameVerLoaded(GameVer),
    NsVerLoaded(NeverSinkVersionInfo),
    FiltersLoaded(Vec<FilterItem>),
    ZoneLoaded(ZoneInfo),
    LogLine(String),
    LogLines(Vec<String>),
    IniUpdated(GameIniInfo, String),
    Task(TaskEvent),
    UpdateChecked(Result<UpdateInfo, String>),
    FilterOpDone {
        msg: Result<String, String>,
        filters: Vec<FilterItem>,
        ns_ver: Option<NeverSinkVersionInfo>,
    },
}

pub struct HelperApp {
    tx: Sender<UiEvent>,
    rx: Receiver<UiEvent>,
    ctx_ref: egui::Context,

    tab: Tab,
    game_path: PathBuf,
    info: AppInfo,
    game_ver: GameVer,
    ver_loading: bool,
    watch: WatchStatus,
    ini: GameIniInfo,
    opts: PatchOpts,
    target_sc: bool,

    // Map alpha editable text inputs
    geo_input: String,
    walk_input: String,

    // Logs / Task state
    logs: Vec<String>,
    busy: bool,
    task_name: String,
    cancellable: bool,
    cancel_flag: Option<Arc<AtomicBool>>,
    log_modal_open: bool,

    // Filters state
    filters: Vec<FilterItem>,
    filter_busy: bool,
    ns_tier_idx: usize,
    ns_ver: NeverSinkVersionInfo,

    // Campaign state
    campaign: CampaignData,
    selected_act: u32,
    only_perm: bool,
    follow_zone: bool,
    zone: ZoneInfo,
    done_steps: HashSet<String>,
    scroll_to_zone: Option<String>,
    last_zone_poll: Instant,

    // Modals
    help_open: bool,
    update_open: bool,
    update_loading: bool,
    update_info: Option<UpdateInfo>,
    update_err: String,

    // Status toast / timer
    last_poll: Instant,
    copy_feedback_until: Option<Instant>,
}

fn find_pingfang_ttc() -> Option<PathBuf> {
    let direct = Path::new("/System/Library/Fonts/PingFang.ttc");
    if direct.is_file() {
        return Some(direct.to_path_buf());
    }
    let assets_v2 = Path::new("/System/Library/AssetsV2");
    if let Ok(ents) = std::fs::read_dir(assets_v2) {
        let mut font_dirs: Vec<PathBuf> = ents
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with("com_apple_MobileAsset_Font") {
                    Some(e.path())
                } else {
                    None
                }
            })
            .collect();
        font_dirs.sort();
        font_dirs.reverse();
        for fdir in font_dirs {
            if let Ok(sub) = std::fs::read_dir(fdir) {
                for s in sub.flatten() {
                    let cand = s.path().join("AssetData/PingFang.ttc");
                    if cand.is_file() {
                        return Some(cand);
                    }
                }
            }
        }
    }
    None
}

fn parse_ttc_postscript_names(d: &[u8]) -> HashMap<String, u32> {
    let mut out = HashMap::new();
    if d.len() < 16 || &d[0..4] != b"ttcf" {
        return out;
    }
    let num = u32::from_be_bytes([d[8], d[9], d[10], d[11]]) as usize;
    if d.len() < 12 + num * 4 {
        return out;
    }
    for i in 0..num {
        let off = u32::from_be_bytes([
            d[12 + i * 4],
            d[12 + i * 4 + 1],
            d[12 + i * 4 + 2],
            d[12 + i * 4 + 3],
        ]) as usize;
        if off + 12 > d.len() {
            continue;
        }
        let nt = u16::from_be_bytes([d[off + 4], d[off + 5]]) as usize;
        for ti in 0..nt {
            let t_off = off + 12 + ti * 16;
            if t_off + 16 > d.len() {
                break;
            }
            if &d[t_off..t_off + 4] == b"name" {
                let toff = u32::from_be_bytes([
                    d[t_off + 8],
                    d[t_off + 9],
                    d[t_off + 10],
                    d[t_off + 11],
                ]) as usize;
                if toff + 6 > d.len() {
                    break;
                }
                let cnt = u16::from_be_bytes([d[toff + 2], d[toff + 3]]) as usize;
                let s_off = u16::from_be_bytes([d[toff + 4], d[toff + 5]]) as usize;
                let mut best: Option<String> = None;
                for ni in 0..cnt {
                    let n_off = toff + 6 + ni * 12;
                    if n_off + 12 > d.len() {
                        break;
                    }
                    let pid = u16::from_be_bytes([d[n_off], d[n_off + 1]]);
                    let nid = u16::from_be_bytes([d[n_off + 6], d[n_off + 7]]);
                    if nid != 6 {
                        continue;
                    }
                    let len = u16::from_be_bytes([d[n_off + 8], d[n_off + 9]]) as usize;
                    let str_off = u16::from_be_bytes([d[n_off + 10], d[n_off + 11]]) as usize;
                    let start = toff + s_off + str_off;
                    let end = start + len;
                    if end > d.len() {
                        continue;
                    }
                    let raw = &d[start..end];
                    let decoded = if pid == 0 || pid == 3 {
                        let units: Vec<u16> = raw
                            .chunks_exact(2)
                            .map(|c| u16::from_be_bytes([c[0], c[1]]))
                            .collect();
                        String::from_utf16_lossy(&units)
                    } else {
                        String::from_utf8_lossy(raw).into_owned()
                    };
                    best = Some(decoded);
                    if pid == 3 {
                        break;
                    }
                }
                if let Some(ps) = best {
                    out.insert(ps, i as u32);
                }
                break;
            }
        }
    }
    out
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let prop_defaults = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mono_defaults = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();

    let mut installed_pf = false;
    if let Some(pf_path) = find_pingfang_ttc() {
        if let Ok(bytes) = std::fs::read(&pf_path) {
            let faces = parse_ttc_postscript_names(&bytes);
            let idx_reg = faces.get("PingFangSC-Regular").copied().unwrap_or(3);
            let idx_med = faces.get("PingFangSC-Medium").copied().unwrap_or(7);
            let idx_semi = faces.get("PingFangSC-Semibold").copied().unwrap_or(11);

            let blob: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(bytes);
            // PingFangSC has hhea ascent=+1.06, descent=-0.34, lineGap=0 -> visual center ~ +0.39 vs box +0.36
            let pf_tweak = FontTweak {
                y_offset_factor: 0.03,
                ..Default::default()
            };

            let mut fd_reg = FontData::from_blob(blob.clone(), idx_reg);
            fd_reg.tweak = pf_tweak.clone();
            let mut fd_med = FontData::from_blob(blob.clone(), idx_med);
            fd_med.tweak = pf_tweak.clone();
            let mut fd_semi = FontData::from_blob(blob, idx_semi);
            fd_semi.tweak = pf_tweak;

            fonts.font_data.insert("pf_regular".into(), fd_reg.into());
            fonts.font_data.insert("pf_medium".into(), fd_med.into());
            fonts.font_data.insert("pf_semibold".into(), fd_semi.into());

            let mut f_reg = vec!["pf_regular".to_owned()];
            f_reg.extend(prop_defaults.clone());
            fonts.families.insert(FontFamily::Proportional, f_reg);

            let mut f_med = vec!["pf_medium".to_owned(), "pf_regular".to_owned()];
            f_med.extend(prop_defaults.clone());
            fonts.families.insert(font_medium(), f_med);

            let mut f_semi = vec![
                "pf_semibold".to_owned(),
                "pf_medium".to_owned(),
                "pf_regular".to_owned(),
            ];
            f_semi.extend(prop_defaults.clone());
            fonts.families.insert(font_semibold(), f_semi);

            installed_pf = true;
        }
    }

    if !installed_pf {
        for p in [
            "/System/Library/Fonts/STHeiti Medium.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/System/Library/Fonts/STHeiti Light.ttc",
        ] {
            if let Ok(bytes) = std::fs::read(p) {
                let fd = FontData::from_owned(bytes);
                fonts.font_data.insert("mac_cjk".to_owned(), fd.into());
                let mut f_reg = vec!["mac_cjk".to_owned()];
                f_reg.extend(prop_defaults.clone());
                fonts.families.insert(FontFamily::Proportional, f_reg.clone());
                fonts.families.insert(font_medium(), f_reg.clone());
                fonts.families.insert(font_semibold(), f_reg);
                break;
            }
        }
    }

    if let Ok(bytes) = std::fs::read("/System/Library/Fonts/Menlo.ttc") {
        fonts
            .font_data
            .insert("mac_mono".to_owned(), FontData::from_owned(bytes).into());
        let mut f_mono = vec!["mac_mono".to_owned()];
        if installed_pf {
            f_mono.push("pf_regular".to_owned());
        } else if fonts.font_data.contains_key("mac_cjk") {
            f_mono.push("mac_cjk".to_owned());
        }
        f_mono.extend(mono_defaults);
        fonts.families.insert(FontFamily::Monospace, f_mono);
    } else if installed_pf {
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .push("pf_regular".to_owned());
    }

    ctx.set_fonts(fonts);
}

pub fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::light();
    visuals.window_fill = BG_CARD;
    visuals.panel_fill = BG_APP;
    visuals.faint_bg_color = BG_SOFT;
    visuals.extreme_bg_color = BG_CARD;
    visuals.selection.bg_fill = BLUE_SOFT;
    visuals.selection.stroke = Stroke::new(1.0, BLUE);
    visuals.window_stroke = Stroke::new(1.0, BORDER);
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.inactive.bg_fill = BG_CARD;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(7);
    visuals.widgets.hovered.bg_fill = BG_TINT;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BLUE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(7);
    visuals.widgets.active.bg_fill = BLUE_SOFT;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, BLUE);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, BLUE);
    visuals.widgets.active.corner_radius = CornerRadius::same(7);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.global_style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    style.spacing.window_margin = Margin::same(14);
    style.text_styles.insert(
        egui::TextStyle::Body,
        FontId::new(13.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Button,
        FontId::new(12.5, FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Small,
        FontId::new(11.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Heading,
        FontId::new(17.0, font_semibold()),
    );
    style.text_styles.insert(
        egui::TextStyle::Monospace,
        FontId::new(11.5, FontFamily::Monospace),
    );
    ctx.set_global_style(style);
}

impl HelperApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_fonts(&cc.egui_ctx);
        apply_theme(&cc.egui_ctx);

        let (tx, rx) = mpsc::channel();
        let cfg = load_app_config();
        let target_sc = cfg.last_lang != "zh";
        let done_steps = load_campaign_done();
        let campaign = load_campaign_data();
        let ns_ver = crate::filters::ns_version_info(&cfg);

        let app = Self {
            tx,
            rx,
            ctx_ref: cc.egui_ctx.clone(),
            tab: Tab::Dashboard,
            game_path: PathBuf::from(&cfg.path),
            info: AppInfo {
                version: APP_VERSION.to_string(),
                state: "?".to_string(),
                ..Default::default()
            },
            game_ver: GameVer::default(),
            ver_loading: true,
            watch: WatchStatus::default(),
            ini: GameIniInfo::default(),
            opts: cfg.opts,
            target_sc,
            geo_input: "0.15".to_string(),
            walk_input: "1".to_string(),
            logs: vec!["$ poe2zh ready — 正在加载游戏状态…".to_string()],
            busy: false,
            task_name: String::new(),
            cancellable: false,
            cancel_flag: None,
            log_modal_open: false,
            filters: Vec::new(),
            filter_busy: false,
            ns_tier_idx: 1, // 1-REGULAR
            ns_ver,
            campaign,
            selected_act: 1,
            only_perm: false,
            follow_zone: true,
            zone: ZoneInfo::default(),
            done_steps,
            scroll_to_zone: None,
            last_zone_poll: Instant::now() - Duration::from_secs(10),
            help_open: false,
            update_open: false,
            update_loading: false,
            update_info: None,
            update_err: String::new(),
            last_poll: Instant::now(),
            copy_feedback_until: None,
        };
        app.spawn_initial_load();
        app
    }

    fn push_log(&mut self, line: impl Into<String>) {
        self.logs.push(line.into());
        if self.logs.len() > 600 {
            let drain = self.logs.len() - 600;
            self.logs.drain(0..drain);
        }
    }

    fn spawn_initial_load(&self) {
        let tx = self.tx.clone();
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            let g = detect_game();
            let info = build_app_info(&g, None);
            let ini = get_game_ini(&g);
            let filters = list_filters(&g).unwrap_or_default();
            let zone = get_current_zone(&g);
            let watch = watch_status(&g, &info.state);
            let cached_gv = game_ver_cached(&g);
            let _ = tx.send(UiEvent::InfoLoaded {
                info,
                ini,
                filters,
                zone,
                watch,
                cached_gv,
            });
            ctx.request_repaint();

            if valid_game(&g) {
                let gv = game_ver_refresh(&g, false);
                let _ = tx.send(UiEvent::GameVerLoaded(gv));
                ctx.request_repaint();
            }
            let ns = neversink_version();
            let _ = tx.send(UiEvent::NsVerLoaded(ns));
            ctx.request_repaint();
        });
    }

    fn spawn_refresh(&mut self, force_ver: bool) {
        if self.busy {
            return;
        }
        self.ver_loading = true;
        let g = self.game_path.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            let g = if valid_game(&g) { g } else { detect_game() };
            let info = build_app_info(&g, None);
            let ini = get_game_ini(&g);
            let filters = list_filters(&g).unwrap_or_default();
            let zone = get_current_zone(&g);
            let watch = watch_status(&g, &info.state);
            let cached_gv = game_ver_cached(&g);
            let _ = tx.send(UiEvent::InfoLoaded {
                info,
                ini,
                filters,
                zone,
                watch,
                cached_gv,
            });
            ctx.request_repaint();

            if valid_game(&g) {
                let gv = game_ver_refresh(&g, force_ver);
                let _ = tx.send(UiEvent::GameVerLoaded(gv));
                ctx.request_repaint();
            }
        });
    }

    fn spawn_refresh_after_task(&self, g: PathBuf, done_state: String) {
        let tx = self.tx.clone();
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            let cached = if done_state.is_empty() {
                None
            } else {
                Some((done_state, String::new()))
            };
            let info = build_app_info(&g, cached);
            let watch = watch_status(&g, &info.state);
            let _ = tx.send(UiEvent::StateRefreshed { info, watch });
            ctx.request_repaint();
        });
    }

    fn start_localize(&mut self, sc: bool) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.cancellable = true;
        self.task_name = if sc {
            "汉化（简中）".to_string()
        } else {
            "汉化（繁中）".to_string()
        };
        let flag = Arc::new(AtomicBool::new(false));
        self.cancel_flag = Some(flag.clone());
        self.logs.clear();
        self.push_log(format!("$ 开始执行{}……", self.task_name));

        let g = self.game_path.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            run_localize_task(g, sc, flag, move |ev| {
                let _ = tx.send(UiEvent::Task(ev));
                ctx.request_repaint();
            });
        });
    }

    fn start_restore(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.cancellable = false;
        self.task_name = "还原英文".to_string();
        self.cancel_flag = None;
        self.logs.clear();
        self.push_log("$ 开始还原英文原版……");

        let g = self.game_path.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            run_restore_task(g, move |ev| {
                let _ = tx.send(UiEvent::Task(ev));
                ctx.request_repaint();
            });
        });
    }

    fn start_update_game(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.cancellable = false;
        self.task_name = "准备更新游戏".to_string();
        self.cancel_flag = None;
        self.logs.clear();
        self.push_log("$ 准备更新游戏……");

        let g = self.game_path.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            run_update_game_task(g, move |ev| {
                let _ = tx.send(UiEvent::Task(ev));
                ctx.request_repaint();
            });
        });
    }

    fn cancel_task(&mut self) {
        if let Some(ref flag) = self.cancel_flag {
            if self.cancellable && !flag.swap(true, Ordering::Relaxed) {
                self.cancellable = false;
                self.push_log("⚠️ 正在取消任务并清理临时文件……");
            }
        }
    }

    fn run_preflight(&self) {
        let g = self.game_path.clone();
        let st = self.info.state.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            let st_eff = if valid_game(&g) && (st.is_empty() || st == "?") {
                read_state(&g).0
            } else {
                st
            };
            let pf = preflight_checks(&g, &st_eff);
            let _ = tx.send(UiEvent::LogLines(pf.lines));
            ctx.request_repaint();
        });
    }

    fn run_verify_backup(&self) {
        let g = self.game_path.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            let bi = verify_backup(&g);
            let _ = tx.send(UiEvent::LogLines(bi.lines));
            ctx.request_repaint();
        });
    }

    fn run_diagnose(&self) {
        let g = self.game_path.clone();
        let st = self.info.state.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            match diagnose_logs(&g, &st) {
                Ok(lines) => {
                    let _ = tx.send(UiEvent::LogLines(lines));
                }
                Err(e) => {
                    let _ = tx.send(UiEvent::LogLine(format!("❌ {}", e)));
                }
            }
            ctx.request_repaint();
        });
    }

    fn run_ini_action<F>(&self, f: F)
    where
        F: FnOnce(&std::path::Path) -> Result<String, String> + Send + 'static,
    {
        let g = self.game_path.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            let msg = match f(&g) {
                Ok(m) => m,
                Err(e) => format!("❌ {}", e),
            };
            let ini = get_game_ini(&g);
            let _ = tx.send(UiEvent::IniUpdated(ini, msg));
            ctx.request_repaint();
        });
    }

    fn choose_game_dir(&mut self) {
        let folder = rfd::FileDialog::new()
            .set_title("选择流放之路2 游戏目录")
            .pick_folder();
        let Some(p) = folder else { return };
        if !valid_game(&p) {
            self.push_log("❌ 所选目录不是有效的官网版（Content.ggpk）或 Steam 版（Bundles2/_.index.bin）游戏目录");
            return;
        }
        save_game_path(&p);
        self.game_path = p;
        self.spawn_refresh(false);
    }

    fn launch(&self) {
        let g = self.game_path.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            let msg = match launch_game(&g) {
                Ok(m) => format!("› {}", m),
                Err(e) => format!("❌ {}", e),
            };
            let _ = tx.send(UiEvent::LogLine(msg));
            ctx.request_repaint();
        });
    }

    fn save_opts(&self) {
        let mut cfg = load_app_config();
        cfg.opts = self.opts.clone();
        let _ = save_app_config(&cfg);
    }

    fn open_update_modal(&mut self) {
        self.update_open = true;
        self.update_loading = true;
        self.update_err.clear();
        let tx = self.tx.clone();
        let ctx = self.ctx_ref.clone();
        std::thread::spawn(move || {
            let res = check_update();
            let _ = tx.send(UiEvent::UpdateChecked(res));
            ctx.request_repaint();
        });
    }

    fn sync_zone_to_act(&mut self, force_scroll: bool) {
        if !self.zone.found {
            return;
        }
        let target = self.campaign.acts.iter().find_map(|act| {
            act.zones.iter().find_map(|z| {
                if (!self.zone.area_id.is_empty() && z.id == self.zone.area_id)
                    || (!self.zone.name.is_empty() && z.zh == self.zone.name)
                {
                    Some((act.act, z.id.clone()))
                } else {
                    None
                }
            })
        });
        if let Some((act_num, zid)) = target {
            if self.follow_zone || force_scroll {
                self.selected_act = act_num;
                self.scroll_to_zone = Some(zid);
            }
        }
    }

    fn drain_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                UiEvent::InfoLoaded {
                    info,
                    ini,
                    filters,
                    zone,
                    watch,
                    cached_gv,
                } => {
                    if !info.path.is_empty() {
                        self.game_path = PathBuf::from(&info.path);
                    }
                    let first_ready = self.logs.len() == 1 && self.logs[0].contains("正在加载");
                    if first_ready {
                        self.logs.clear();
                        if info.valid {
                            self.push_log("$ poe2zh ready — 等待操作");
                        } else {
                            self.push_log("⚠️ 未自动识别到游戏目录，请点击「更改」手动选择。");
                        }
                    }
                    self.info = info;
                    if !ini.map_geo_alpha.is_empty() {
                        self.geo_input = ini.map_geo_alpha.clone();
                    }
                    if !ini.map_walk_alpha.is_empty() {
                        self.walk_input = ini.map_walk_alpha.clone();
                    }
                    self.ini = ini;
                    self.filters = filters;
                    let zone_changed =
                        zone.area_id != self.zone.area_id || zone.name != self.zone.name;
                    self.zone = zone;
                    if zone_changed && self.follow_zone {
                        self.sync_zone_to_act(false);
                    }
                    self.watch = watch;
                    if !cached_gv.local.is_empty() {
                        self.game_ver = cached_gv;
                    }
                }
                UiEvent::StateRefreshed { info, watch } => {
                    self.info = info;
                    self.watch = watch;
                }
                UiEvent::GameVerLoaded(gv) => {
                    self.game_ver = gv;
                    self.ver_loading = false;
                }
                UiEvent::NsVerLoaded(ns) => {
                    self.ns_ver = ns;
                }
                UiEvent::FiltersLoaded(list) => {
                    self.filters = list;
                }
                UiEvent::ZoneLoaded(zone) => {
                    let changed = zone.area_id != self.zone.area_id || zone.name != self.zone.name;
                    self.zone = zone;
                    if changed && self.follow_zone {
                        self.sync_zone_to_act(false);
                    }
                }
                UiEvent::LogLine(l) => self.push_log(l),
                UiEvent::LogLines(lines) => {
                    for l in lines {
                        self.push_log(l);
                    }
                }
                UiEvent::IniUpdated(ini, msg) => {
                    if !ini.map_geo_alpha.is_empty() {
                        self.geo_input = ini.map_geo_alpha.clone();
                    }
                    if !ini.map_walk_alpha.is_empty() {
                        self.walk_input = ini.map_walk_alpha.clone();
                    }
                    self.ini = ini;
                    self.push_log(msg);
                }
                UiEvent::Task(tev) => match tev {
                    TaskEvent::Line(l) => self.push_log(l),
                    TaskEvent::Cancellable(c) => self.cancellable = c,
                    TaskEvent::Finished { done_state } => {
                        self.busy = false;
                        self.cancellable = false;
                        self.cancel_flag = None;
                        self.task_name.clear();
                        self.spawn_refresh_after_task(self.game_path.clone(), done_state);
                    }
                },
                UiEvent::UpdateChecked(res) => {
                    self.update_loading = false;
                    match res {
                        Ok(u) => self.update_info = Some(u),
                        Err(e) => self.update_err = e,
                    }
                }
                UiEvent::FilterOpDone {
                    msg,
                    filters,
                    ns_ver,
                } => {
                    self.filter_busy = false;
                    self.filters = filters;
                    if let Some(ns) = ns_ver {
                        self.ns_ver = ns;
                    }
                    match msg {
                        Ok(m) => self.push_log(m),
                        Err(e) => self.push_log(format!("❌ {}", e)),
                    }
                }
            }
        }
    }

    fn maybe_poll(&mut self) {
        let now = Instant::now();
        if self.tab == Tab::Campaign
            && self.follow_zone
            && valid_game(&self.game_path)
            && now.duration_since(self.last_zone_poll) >= Duration::from_secs(4)
        {
            self.last_zone_poll = now;
            let g = self.game_path.clone();
            let tx = self.tx.clone();
            let ctx = self.ctx_ref.clone();
            std::thread::spawn(move || {
                let z = get_current_zone(&g);
                let _ = tx.send(UiEvent::ZoneLoaded(z));
                ctx.request_repaint();
            });
        }
        if now.duration_since(self.last_poll) >= Duration::from_secs(6) && !self.busy {
            self.last_poll = now;
            let running = backend::game_running();
            self.info.running = running;
            self.ini.running = running;
        }
    }

    fn copy_logs(&mut self, ctx: &egui::Context) {
        ctx.copy_text(self.logs.join("\n"));
        self.copy_feedback_until = Some(Instant::now() + Duration::from_secs(1));
    }

    // ── Rendering ──

    fn draw_top_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("流放之路 2 汉化助手")
                    .family(font_semibold())
                    .size(18.0)
                    .color(TEXT_PRIMARY),
            );
            pill(
                ui,
                &format!("v{}", APP_VERSION),
                BG_CARD,
                BORDER,
                TEXT_MUTED,
                11.0,
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_btn(ui, IconKind::Help, "使用说明").clicked() {
                    self.help_open = true;
                }
                if icon_btn(ui, IconKind::Download, "检查更新").clicked() {
                    self.open_update_modal();
                }
                if icon_btn(ui, IconKind::Refresh, "重新检查").clicked() {
                    self.spawn_refresh(true);
                }

                // 常用 dropdown menu (centered text + crisp vector chevron)
                let quick_btn = dropdown_btn(ui, "常用", Vec2::new(64.0, 26.0));
                Popup::menu(&quick_btn).show(|ui| {
                    ui.set_min_width(148.0);
                    let items = [
                        ("官方市集", "trade"),
                        ("PoE2DB 资料库", "poe2db"),
                        ("FilterBlade", "filterblade"),
                        ("Maxroll 攻略", "maxroll"),
                    ];
                    for (label, id) in items {
                        if ui.button(label).clicked() {
                            if let Err(e) = open_quick_link(id) {
                                self.push_log(format!("❌ {}", e));
                            }
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui.button("Preferences 目录").clicked() {
                        if let Err(e) = open_prefs_dir(&self.game_path) {
                            self.push_log(format!("❌ {}", e));
                        }
                        ui.close();
                    }
                });

                // Segmented Tab Switch (custom dead-center painted pills)
                Frame::new()
                    .fill(BG_TINT)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(2))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        // Reverse order because right_to_left parent layout
                        for (tab, label) in [
                            (Tab::Campaign, "剧情"),
                            (Tab::Filters, "过滤器"),
                            (Tab::Dashboard, "控制台"),
                        ] {
                            let active = self.tab == tab;
                            if seg_btn(ui, label, active, Vec2::new(56.0, 22.0), TEXT_PRIMARY)
                                .clicked()
                            {
                                self.tab = tab;
                                if tab == Tab::Campaign {
                                    self.last_zone_poll = Instant::now() - Duration::from_secs(10);
                                }
                            }
                        }
                    });
            });
        });
    }

    fn draw_terminal_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        card_frame().inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(">_")
                        .family(FontFamily::Monospace)
                        .size(12.5)
                        .color(BLUE),
                );
                ui.label(
                    RichText::new("poe2zh — 终端输出")
                        .family(font_medium())
                        .size(12.5)
                        .color(TEXT_PRIMARY),
                );
                if self.busy {
                    ui.add(egui::Spinner::new().size(13.0).color(BLUE));
                    ui.label(
                        RichText::new(format!("进行中：{}", self.task_name))
                            .size(11.5)
                            .color(BLUE),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_btn(ui, IconKind::Expand, "展开完整终端").clicked() {
                        self.log_modal_open = true;
                    }
                    let copied = self
                        .copy_feedback_until
                        .map(|t| Instant::now() < t)
                        .unwrap_or(false);
                    if icon_btn(
                        ui,
                        IconKind::Copy,
                        if copied { "已复制" } else { "复制日志" },
                    )
                    .clicked()
                    {
                        self.copy_logs(&ctx);
                    }
                    if self.busy
                        && self.cancellable
                        && icon_btn(ui, IconKind::Cancel, "取消当前任务").clicked()
                    {
                        self.cancel_task();
                    }
                    if icon_btn(ui, IconKind::Diag, "日志体检（只读）").clicked() {
                        self.run_diagnose();
                    }
                });
            });
            ui.add_space(4.0);
            Frame::new()
                .fill(BG_SOFT)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::symmetric(9, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ScrollArea::vertical()
                        .id_salt("top_term_scroll")
                        .max_height(38.0)
                        .min_scrolled_height(34.0)
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            let start = self.logs.len().saturating_sub(40);
                            for line in &self.logs[start..] {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(line)
                                            .family(FontFamily::Monospace)
                                            .size(11.5)
                                            .color(log_color(line)),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                });
        });
    }

    fn draw_watch_banner(&mut self, ui: &mut Ui) {
        if !self.watch.needs_repatch {
            return;
        }
        Frame::new()
            .fill(AMBER_BG)
            .stroke(Stroke::new(1.0, AMBER_BORDER))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&self.watch.msg).size(12.0).color(AMBER));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let sc = self.watch.last_lang != "zh";
                        if primary_btn(ui, "一键重新汉化", !self.busy, Vec2::new(104.0, 26.0))
                            .clicked()
                        {
                            self.target_sc = sc;
                            self.start_localize(sc);
                        }
                    });
                });
            });
    }

    fn draw_dashboard(&mut self, ui: &mut Ui) {
        ui.columns(2, |cols| {
            cols[0].spacing_mut().item_spacing.y = 9.0;
            self.draw_left_col(&mut cols[0]);
            cols[1].spacing_mut().item_spacing.y = 9.0;
            self.draw_right_col(&mut cols[1]);
        });
    }

    fn draw_left_col(&mut self, ui: &mut Ui) {
        // 1. Status card
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let (dot_col, state_title) = match self.info.state.as_str() {
                "ZHS" => (GREEN, "简体中文"),
                "ZH" => (BLUE, "繁体中文"),
                "EN" => (TEXT_MUTED, "英文原版"),
                _ => {
                    if !self.info.valid {
                        (RED, "未找到游戏")
                    } else {
                        (AMBER, "未识别")
                    }
                }
            };
            ui.horizontal(|ui| {
                let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                ui.painter().circle_filled(dot_rect.center(), 4.5, dot_col);
                ui.label(
                    RichText::new(state_title)
                        .family(font_semibold())
                        .size(20.0)
                        .color(TEXT_PRIMARY),
                );
                if self.info.valid {
                    let mode_label = if self.info.mode == "steam" {
                        "Steam 版"
                    } else {
                        "官网版"
                    };
                    pill(ui, mode_label, BG_SOFT, BORDER, TEXT_SECONDARY, 11.0);
                }
                if self.info.running {
                    pill(
                        ui,
                        "运行中",
                        GREEN_BG,
                        Color32::from_rgb(0xbb, 0xf7, 0xd0),
                        GREEN_TEXT,
                        11.0,
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    Frame::new()
                        .fill(BG_SOFT)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::same(2))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            // Reverse for right_to_left: 简中 first on right, 繁中 left of it
                            for (is_sc, label) in [(true, "简中"), (false, "繁中")] {
                                let active = self.target_sc == is_sc;
                                if seg_btn(ui, label, active, Vec2::new(44.0, 22.0), BLUE).clicked() {
                                    self.target_sc = is_sc;
                                }
                            }
                        });
                });
            });

            ui.add_space(5.0);
            if self.info.valid {
                let ver_line = if !self.game_ver.local.is_empty() {
                    let srv_part = if !self.game_ver.server_ver.is_empty() {
                        format!(" · 官方 {}", self.game_ver.server_ver)
                    } else if self.ver_loading {
                        " · 正在核对官方版本…".to_string()
                    } else if !self.game_ver.err.is_empty() {
                        format!(" · {}", self.game_ver.err)
                    } else {
                        String::new()
                    };
                    let status_part = if self.game_ver.steam_pending {
                        " · 有待装更新"
                    } else if self.game_ver.newer {
                        " · 有新版"
                    } else if !self.game_ver.server_ver.is_empty() {
                        " · 已是最新"
                    } else {
                        ""
                    };
                    format!(
                        "{}{}{}{}",
                        if self.info.mode == "steam" {
                            "Steam "
                        } else {
                            "本机 "
                        },
                        self.game_ver.local,
                        srv_part,
                        status_part
                    )
                } else if self.ver_loading {
                    "正在读取游戏版本…".to_string()
                } else {
                    "未读取到版本信息".to_string()
                };
                ui.label(
                    RichText::new(ver_line).size(11.5).color(
                        if self.game_ver.newer || self.game_ver.steam_pending {
                            AMBER
                        } else {
                            TEXT_MUTED
                        },
                    ),
                );
                let mut dates = Vec::new();
                if !self.game_ver.local_date.is_empty() {
                    dates.push(format!("本机更新 {}", self.game_ver.local_date));
                }
                if !self.game_ver.server_date.is_empty() {
                    dates.push(format!("官方发布 {}", self.game_ver.server_date));
                }
                if !dates.is_empty() {
                    ui.label(RichText::new(dates.join(" · ")).size(11.0).color(TEXT_MUTED));
                }
                if !self.info.state_err.is_empty() {
                    ui.label(RichText::new(&self.info.state_err).size(11.0).color(RED));
                }
                if self.game_ver.steam_pending {
                    ui.add_space(4.0);
                    if small_btn(ui, "还原并打开 Steam 更新", !self.busy).clicked() {
                        self.start_update_game();
                    }
                }
            } else {
                ui.label(
                    RichText::new("请选择 Steam 版或官网独立版《流放之路 2》目录。")
                        .size(11.5)
                        .color(TEXT_MUTED),
                );
            }

            ui.add_space(6.0);
            soft_divider(ui);
            ui.add_space(5.0);

            // 游戏目录 row
            ui.horizontal(|ui| {
                ui.label(RichText::new("游戏目录").size(12.0).color(TEXT_MUTED));
                let shown = shorten_path(&self.info.path, 34);
                ui.label(RichText::new(shown).size(11.5).color(TEXT_SECONDARY));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_btn(ui, "打开", self.info.valid).clicked() {
                        open_folder(&self.game_path);
                    }
                    if small_btn(ui, "更改", !self.busy).clicked() {
                        self.choose_game_dir();
                    }
                });
            });

            ui.add_space(2.0);

            // 原版备份 row
            ui.horizontal(|ui| {
                ui.label(RichText::new("原版备份").size(12.0).color(TEXT_MUTED));
                if self.info.has_official {
                    pill(
                        ui,
                        "已备份",
                        GREEN_BG,
                        Color32::from_rgb(0xbb, 0xf7, 0xd0),
                        GREEN_TEXT,
                        10.5,
                    );
                } else {
                    pill(ui, "未备份", BG_SOFT, BORDER, TEXT_MUTED, 10.5);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_btn(ui, "打开", self.info.has_official).clicked() {
                        if let Err(e) = open_backup(&self.game_path) {
                            self.push_log(format!("❌ {}", e));
                        }
                    }
                    if small_btn(ui, "校验备份", self.info.valid && !self.busy).clicked() {
                        self.run_verify_backup();
                    }
                    if small_btn(ui, "预检", self.info.valid && !self.busy).clicked() {
                        self.run_preflight();
                    }
                });
            });
        });

        // 2. Primary Action Buttons (all custom centered)
        let can_act = self.info.valid && !self.busy && !self.info.running;
        let loc_label = if self.target_sc {
            "一键汉化（简中）"
        } else {
            "一键汉化（繁中）"
        };
        let avail_w = ui.available_width();
        ui.horizontal(|ui| {
            let half = (avail_w - 8.0) * 0.5;
            if primary_btn(ui, loc_label, can_act, Vec2::new(half, 36.0)).clicked() {
                self.start_localize(self.target_sc);
            }
            let can_restore = can_act && self.info.has_official && is_localized(&self.info.state);
            if secondary_btn(ui, "还原英文", can_restore, Vec2::new(half, 36.0)).clicked() {
                self.start_restore();
            }
        });
        let launch_label = match self.info.state.as_str() {
            "ZHS" => "进入游戏（简体中文）",
            "ZH" => "进入游戏（繁体中文）",
            _ => "进入游戏",
        };
        if secondary_btn(ui, launch_label, can_act, Vec2::new(avail_w, 34.0)).clicked() {
            self.launch();
        }

        // 3. 简中补丁选项 card
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("简中补丁选项")
                        .family(font_semibold())
                        .size(13.0)
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new("选完点「一键汉化」生效")
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                });
            });
            ui.add_space(4.0);
            let mut changed = false;
            ui.columns(2, |c| {
                if toggle_tile(
                    &mut c[0],
                    "加粗字体",
                    "NotoSansSC-SemiBold",
                    self.opts.font_bold,
                    true,
                ) {
                    self.opts.font_bold = !self.opts.font_bold;
                    changed = true;
                }
                if toggle_tile(
                    &mut c[1],
                    "主线 ★★ 标注",
                    "仅主线 type=0 前置",
                    self.opts.mark_main_quests,
                    true,
                ) {
                    self.opts.mark_main_quests = !self.opts.mark_main_quests;
                    changed = true;
                }
            });
            if toggle_tile(
                ui,
                "常用术语微调词典",
                "等长替换少量台译（流亡黯道→流放之路、丝克玛→塞凯玛等）",
                self.opts.glossary,
                true,
            ) {
                self.opts.glossary = !self.opts.glossary;
                changed = true;
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("任务追踪字号")
                            .family(font_medium())
                            .size(12.5)
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new("右侧任务标题 / 目标文字大小")
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    Frame::new()
                        .fill(BG_SOFT)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::same(2))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            for (val, label) in
                                [("xl", "大号"), ("large", "偏大"), ("std", "标准")]
                            {
                                let active = self.opts.quest_font == val;
                                if seg_btn(ui, label, active, Vec2::new(44.0, 22.0), BLUE)
                                    .clicked()
                                {
                                    self.opts.quest_font = val.to_string();
                                    changed = true;
                                }
                            }
                        });
                });
            });
            if changed {
                self.save_opts();
            }
        });
    }

    fn draw_right_col(&mut self, ui: &mut Ui) {
        let can_ini = self.info.valid && self.ini.exists && !self.info.running;

        // 1. Mac 画面预设 (.ini)
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Mac 画面预设 (.ini)")
                        .family(font_semibold())
                        .size(13.0)
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new("退出游戏切换 · 自动备份")
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                });
            });
            ui.add_space(4.0);
            let status_summary = if !self.ini.exists {
                "尚未检测到 poe2_production_Config.ini（请先启动游戏一次）".to_string()
            } else {
                let mut parts = Vec::new();
                if !self.ini.width.is_empty() && !self.ini.height.is_empty() {
                    parts.push(format!("{}×{}", self.ini.width, self.ini.height));
                }
                if !self.ini.upscale.is_empty() {
                    if !self.ini.upscale_quality.is_empty() {
                        parts.push(format!(
                            "{} ({})",
                            self.ini.upscale, self.ini.upscale_quality
                        ));
                    } else {
                        parts.push(self.ini.upscale.clone());
                    }
                }
                if !self.ini.screenspace.is_empty() {
                    parts.push(format!("屏幕空间特效={}", self.ini.screenspace));
                }
                parts.push(if self.ini.has_backup {
                    "已备份".to_string()
                } else {
                    "未备份".to_string()
                });
                if self.ini.running {
                    parts.push("游戏运行中".to_string());
                }
                parts.join(" · ")
            };
            Frame::new()
                .fill(BG_SOFT)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(status_summary)
                            .family(FontFamily::Monospace)
                            .size(11.0)
                            .color(TEXT_SECONDARY),
                    );
                });
            ui.add_space(5.0);
            let is_m4 = self.ini.width == "1920" && self.ini.screenspace == "0";
            ui.columns(4, |c| {
                let specs = [
                    ("m4perf", "M4 保帧优化", is_m4),
                    ("fps60", "保 60 帧", false),
                    ("sharp2k", "清晰 2K", self.ini.width == "2560"),
                    ("restore", "恢复备份", false),
                ];
                for (i, (id, label, highlight)) in specs.into_iter().enumerate() {
                    let enabled = if id == "restore" {
                        can_ini && self.ini.has_backup
                    } else {
                        can_ini
                    };
                    let btn_w = c[i].available_width();
                    let fill = if highlight { BLUE_SOFT } else { BG_CARD };
                    let stroke_col = if highlight && enabled {
                        BLUE
                    } else {
                        BORDER_STRONG
                    };
                    let fg = if !enabled {
                        TEXT_MUTED
                    } else if highlight {
                        BLUE
                    } else {
                        TEXT_PRIMARY
                    };
                    if custom_btn(
                        &mut c[i],
                        label,
                        enabled,
                        Vec2::new(btn_w, 28.0),
                        fill,
                        Stroke::new(1.0, stroke_col),
                        fg,
                        font_medium(),
                        11.5,
                        CornerRadius::same(7),
                    )
                    .clicked()
                    {
                        let pid = id.to_string();
                        self.run_ini_action(move |g| apply_ini_preset(g, &pid));
                    }
                }
            });
        });

        // 2. 双语与界面 (.ini)
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("双语与界面 (.ini)")
                        .family(font_semibold())
                        .size(13.0)
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_btn(ui, "一键推荐", can_ini).clicked() {
                        self.run_ini_action(|g| set_qol_enhanced(g, true));
                    }
                });
            });
            ui.add_space(4.0);

            let items = self.ini.eng_items;
            let skills = self.ini.eng_skills;
            let perf = self.ini.perf_compact;
            let map_c = self.ini.map_clear;
            let mini = self.ini.mini_life_bar;
            let life = self.ini.life_levels;
            let sock = self.ini.always_sockets;
            let aura = self.ini.aura_icons;
            let mute = self.ini.mute_bg;
            let tri = self.ini.triple_buf;

            ui.columns(2, |c| {
                if toggle_tile(&mut c[0], "物品英文原名", "方便查市集", items, can_ini) {
                    self.run_ini_action(move |g| set_bilingual(g, !items, skills));
                }
                if toggle_tile(&mut c[1], "技能英文原名", "方便抄 BD", skills, can_ini) {
                    self.run_ini_action(move |g| set_bilingual(g, items, !skills));
                }
                if toggle_tile(&mut c[0], "精简 F1 面板", "single 单行模式", perf, can_ini) {
                    self.run_ini_action(move |g| set_perf_overlay(g, !perf));
                }
                if toggle_tile(
                    &mut c[1],
                    "高对比 Tab 地图",
                    "地形 0.15 / 地图 1",
                    map_c,
                    can_ini,
                ) {
                    self.run_ini_action(move |g| set_map_clear(g, !map_c));
                }
                if toggle_tile(&mut c[0], "头顶血蓝条", "推荐开启", mini, can_ini) {
                    self.run_ini_action(move |g| set_ini_toggle(g, "miniLifeBar", !mini));
                }
                if toggle_tile(&mut c[1], "血球数值", "推荐开启", life, can_ini) {
                    self.run_ini_action(move |g| set_ini_toggle(g, "lifeLevels", !life));
                }
                if toggle_tile(&mut c[0], "常驻插槽", "推荐开启", sock, can_ini) {
                    self.run_ini_action(move |g| set_ini_toggle(g, "alwaysSockets", !sock));
                }
                if toggle_tile(&mut c[1], "光环图标", "推荐开启", aura, can_ini) {
                    self.run_ini_action(move |g| set_ini_toggle(g, "auraIcons", !aura));
                }
                if toggle_tile(&mut c[0], "切后台静音", "推荐开启", mute, can_ini) {
                    self.run_ini_action(move |g| set_ini_toggle(g, "muteBg", !mute));
                }
                if toggle_tile(
                    &mut c[1],
                    "三重缓冲",
                    "推荐开启（默认）· 防卡顿",
                    tri,
                    can_ini,
                ) {
                    self.run_ini_action(move |g| set_ini_toggle(g, "tripleBuf", !tri));
                }
            });

            ui.add_space(4.0);
            soft_divider(ui);
            ui.add_space(5.0);

            // Tab 地图参数
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Tab 地图参数")
                            .family(font_semibold())
                            .size(12.5)
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new("0–1 · 推荐 地形 0.15 / 地图 1")
                            .size(10.5)
                            .color(TEXT_MUTED),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_btn(ui, "应用", can_ini).clicked() {
                        let geo = self.geo_input.clone();
                        let walk = self.walk_input.clone();
                        self.run_ini_action(move |g| set_map_alpha(g, &geo, &walk));
                    }
                    alpha_input(ui, &mut self.walk_input);
                    ui.label(RichText::new("地图").size(11.5).color(TEXT_SECONDARY));
                    ui.add_space(4.0);
                    alpha_input(ui, &mut self.geo_input);
                    ui.label(RichText::new("地形").size(11.5).color(TEXT_SECONDARY));
                });
            });
        });
    }

    fn draw_filters(&mut self, ui: &mut Ui) {
        let valid = self.info.valid;
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("NeverSink 官方过滤器")
                        .family(font_semibold())
                        .size(14.0)
                        .color(TEXT_PRIMARY),
                );
                if !self.ns_ver.local_tag.is_empty() {
                    if self.ns_ver.has_update {
                        ui.label(
                            RichText::new(format!(
                                "有新版 {} → {}（{}）",
                                self.ns_ver.local_tag,
                                self.ns_ver.remote_tag,
                                self.ns_ver.remote_date
                            ))
                            .size(11.5)
                            .color(AMBER),
                        );
                    } else {
                        ui.label(
                            RichText::new(format!(
                                "已是最新 {}（{}）",
                                self.ns_ver.local_tag, self.ns_ver.local_date
                            ))
                            .size(11.5)
                            .color(GREEN_TEXT),
                        );
                    }
                } else if !self.ns_ver.remote_tag.is_empty() {
                    ui.label(
                        RichText::new(format!(
                            "最新 Release：{}（{}）",
                            self.ns_ver.remote_tag, self.ns_ver.remote_date
                        ))
                        .size(11.5)
                        .color(AMBER),
                    );
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("ns_tier_combo")
                    .selected_text(NS_TIERS[self.ns_tier_idx].1)
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        for (i, (_, label)) in NS_TIERS.iter().enumerate() {
                            ui.selectable_value(&mut self.ns_tier_idx, i, *label);
                        }
                    });
                if primary_btn(
                    ui,
                    if self.filter_busy { "处理中…" } else { "下载并安装" },
                    valid && !self.filter_busy,
                    Vec2::new(104.0, 28.0),
                )
                .clicked()
                {
                    let tier = NS_TIERS[self.ns_tier_idx].0.to_string();
                    self.filter_busy = true;
                    self.push_log(format!("$ 正在下载 NeverSink {} 并适配语言……", tier));
                    let g = self.game_path.clone();
                    let tx = self.tx.clone();
                    let ctx = self.ctx_ref.clone();
                    std::thread::spawn(move || {
                        let msg = download_neversink(&g, &tier);
                        let filters = list_filters(&g).unwrap_or_default();
                        let ns = neversink_version();
                        let _ = tx.send(UiEvent::FilterOpDone {
                            msg,
                            filters,
                            ns_ver: Some(ns),
                        });
                        ctx.request_repaint();
                    });
                }
                if secondary_btn(
                    ui,
                    "导入本地 .filter",
                    valid && !self.filter_busy,
                    Vec2::new(124.0, 28.0),
                )
                .clicked()
                {
                    if let Some(p) = rfd::FileDialog::new()
                        .set_title("导入 PoE 2 物品过滤器")
                        .add_filter("PoE Filter", &["filter"])
                        .pick_file()
                    {
                        self.filter_busy = true;
                        self.push_log(format!(
                            "$ 正在导入 {}……",
                            p.file_name().and_then(|s| s.to_str()).unwrap_or("")
                        ));
                        let g = self.game_path.clone();
                        let tx = self.tx.clone();
                        let ctx = self.ctx_ref.clone();
                        std::thread::spawn(move || {
                            let msg = import_filter_from_path(&g, &p);
                            let filters = list_filters(&g).unwrap_or_default();
                            let _ = tx.send(UiEvent::FilterOpDone {
                                msg,
                                filters,
                                ns_ver: None,
                            });
                            ctx.request_repaint();
                        });
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_btn(ui, "打开目录", valid).clicked() {
                        if let Err(e) = open_filters_dir(&self.game_path) {
                            self.push_log(format!("❌ {}", e));
                        }
                    }
                    if small_btn(ui, "刷新", valid).clicked() {
                        let g = self.game_path.clone();
                        let tx = self.tx.clone();
                        let ctx = self.ctx_ref.clone();
                        std::thread::spawn(move || {
                            let list = list_filters(&g).unwrap_or_default();
                            let _ = tx.send(UiEvent::FiltersLoaded(list));
                            ctx.request_repaint();
                        });
                    }
                });
            });
        });

        ui.add_space(6.0);

        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let avail_h = (ui.available_height() - 12.0).max(160.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("已安装过滤器（{}）", self.filters.len()))
                        .family(font_semibold())
                        .size(13.0)
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new("进游戏 Esc → 选项 → 界面 → 物品过滤器 选择")
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                });
            });
            ui.add_space(4.0);
            ScrollArea::vertical()
                .id_salt("filters_list_scroll")
                .max_height(avail_h)
                .show(ui, |ui| {
                    if self.filters.is_empty() {
                        ui.add_space(24.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("暂无已安装过滤器，可在上方一键下载 NeverSink 或导入本地 .filter 文件。")
                                    .size(12.0)
                                    .color(TEXT_MUTED),
                            );
                        });
                        return;
                    }
                    let items = self.filters.clone();
                    for item in items {
                        Frame::new()
                            .fill(BG_SOFT)
                            .stroke(Stroke::new(1.0, BORDER))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(&item.name)
                                                .family(font_medium())
                                                .size(12.5)
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.label(
                                            RichText::new(format!(
                                                "{:.1} KB · {}",
                                                item.size as f64 / 1024.0,
                                                item.mod_time
                                            ))
                                            .size(10.5)
                                            .color(TEXT_MUTED),
                                        );
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if small_btn(ui, "删除", valid && !self.filter_busy).clicked()
                                        {
                                            let name = item.name.clone();
                                            let g = self.game_path.clone();
                                            match delete_filter(&g, &name) {
                                                Ok(()) => {
                                                    self.push_log(format!("✅ 已删除过滤器：{}", name));
                                                    self.filters =
                                                        list_filters(&g).unwrap_or_default();
                                                }
                                                Err(e) => self.push_log(format!("❌ {}", e)),
                                            }
                                        }
                                        if small_btn(ui, "转中文", valid && !self.filter_busy)
                                            .clicked()
                                        {
                                            let name = item.name.clone();
                                            self.filter_busy = true;
                                            self.push_log(format!(
                                                "$ 正在适配过滤器语言：{}……",
                                                name
                                            ));
                                            let g = self.game_path.clone();
                                            let tx = self.tx.clone();
                                            let ctx = self.ctx_ref.clone();
                                            std::thread::spawn(move || {
                                                let msg = translate_filter(&g, &name);
                                                let filters = list_filters(&g).unwrap_or_default();
                                                let _ = tx.send(UiEvent::FilterOpDone {
                                                    msg,
                                                    filters,
                                                    ns_ver: None,
                                                });
                                                ctx.request_repaint();
                                            });
                                        }
                                    });
                                });
                            });
                        ui.add_space(4.0);
                    }
                });
        });
    }

    fn draw_campaign(&mut self, ui: &mut Ui) {
        card_frame().inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("剧情助手")
                        .family(font_semibold())
                        .size(14.0)
                        .color(TEXT_PRIMARY),
                );
                Frame::new()
                    .fill(BG_SOFT)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::same(2))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for act_num in 1..=6u32 {
                            let active = self.selected_act == act_num;
                            if seg_btn(
                                ui,
                                &format!("第{}幕", act_num),
                                active,
                                Vec2::new(48.0, 22.0),
                                BLUE,
                            )
                            .clicked()
                            {
                                self.selected_act = act_num;
                            }
                        }
                    });
                if let Some(act) = self
                    .campaign
                    .acts
                    .iter()
                    .find(|a| a.act == self.selected_act)
                {
                    if !act.range.is_empty() {
                        pill(ui, &act.range, BG_SOFT, BORDER, TEXT_MUTED, 10.5);
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_btn(ui, "重置本幕", true).clicked() {
                        if let Some(act) = self
                            .campaign
                            .acts
                            .iter()
                            .find(|a| a.act == self.selected_act)
                        {
                            for z in &act.zones {
                                for s in &z.steps {
                                    self.done_steps.remove(&s.id);
                                }
                            }
                            save_campaign_done(&self.done_steps);
                        }
                    }
                    ui.checkbox(&mut self.follow_zone, RichText::new("跟随区域").size(11.5));
                    ui.checkbox(&mut self.only_perm, RichText::new("仅永久奖励").size(11.5));
                });
            });
            ui.add_space(4.0);
            soft_divider(ui);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let zone_desc = if !self.zone.error.is_empty() {
                    self.zone.error.clone()
                } else if self.zone.found {
                    let name = if !self.zone.name.is_empty() {
                        self.zone.name.clone()
                    } else {
                        self.zone.area_id.clone()
                    };
                    let lvl = if !self.zone.level.is_empty() {
                        format!(" · Lv.{}", self.zone.level)
                    } else {
                        String::new()
                    };
                    format!("当前区域：{}{}（只读 Client.txt）", name, lvl)
                } else {
                    "当前区域：尚未检测到进图日志（仅只读 Client.txt）".to_string()
                };
                ui.label(RichText::new(zone_desc).size(11.5).color(TEXT_SECONDARY));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_btn(ui, "定位当前", self.zone.found).clicked() {
                        self.sync_zone_to_act(true);
                    }
                    if small_btn(ui, "刷新区域", self.info.valid).clicked() {
                        let g = self.game_path.clone();
                        let tx = self.tx.clone();
                        let ctx = self.ctx_ref.clone();
                        std::thread::spawn(move || {
                            let z = get_current_zone(&g);
                            let _ = tx.send(UiEvent::ZoneLoaded(z));
                            ctx.request_repaint();
                        });
                    }
                });
            });
        });

        ui.add_space(6.0);

        let act_opt = self
            .campaign
            .acts
            .iter()
            .find(|a| a.act == self.selected_act)
            .cloned();
        let Some(act) = act_opt else {
            return;
        };
        let avail_h = (ui.available_height() - 4.0).max(200.0);
        let mut done_changed = false;
        let scroll_target = self.scroll_to_zone.take();

        ScrollArea::vertical()
            .id_salt(("campaign_scroll", self.selected_act))
            .max_height(avail_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for z in &act.zones {
                    let steps: Vec<_> = z
                        .steps
                        .iter()
                        .filter(|s| !self.only_perm || s.tags.iter().any(|t| t.k == "perm"))
                        .collect();
                    if self.only_perm && steps.is_empty() {
                        continue;
                    }
                    let is_current = (!self.zone.area_id.is_empty() && z.id == self.zone.area_id)
                        || (!self.zone.name.is_empty() && z.zh == self.zone.name);
                    let resp = Frame::new()
                        .fill(if is_current { BG_TINT } else { BG_CARD })
                        .stroke(Stroke::new(
                            if is_current { 1.5 } else { 1.0 },
                            if is_current { BLUE } else { BORDER },
                        ))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(12, 9))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&z.zh)
                                        .family(font_semibold())
                                        .size(13.0)
                                        .color(if is_current { BLUE } else { TEXT_PRIMARY }),
                                );
                                if !z.lvl.is_empty() {
                                    pill(
                                        ui,
                                        &format!("Lv.{}", z.lvl),
                                        BG_SOFT,
                                        BORDER,
                                        TEXT_MUTED,
                                        10.5,
                                    );
                                }
                                if z.town {
                                    pill(ui, "城镇", GREEN_BG, BORDER, GREEN_TEXT, 10.0);
                                }
                                if z.wp {
                                    pill(ui, "传送点", BLUE_SOFT, BORDER, BLUE, 10.0);
                                }
                                if is_current {
                                    pill(ui, "当前所在", BLUE_SOFT, BLUE, BLUE, 10.0);
                                }
                            });
                            ui.add_space(3.0);
                            for s in steps {
                                let mut checked = self.done_steps.contains(&s.id);
                                ui.horizontal_wrapped(|ui| {
                                    if ui.checkbox(&mut checked, "").changed() {
                                        if checked {
                                            self.done_steps.insert(s.id.clone());
                                        } else {
                                            self.done_steps.remove(&s.id);
                                        }
                                        done_changed = true;
                                    }
                                    let text_col = if checked {
                                        TEXT_MUTED
                                    } else if s.opt {
                                        TEXT_SECONDARY
                                    } else {
                                        TEXT_PRIMARY
                                    };
                                    let mut rt = RichText::new(&s.text).size(12.2).color(text_col);
                                    if checked {
                                        rt = rt.strikethrough();
                                    }
                                    ui.label(rt);
                                    for tag in &s.tags {
                                        let (bg, fg) = match tag.k.as_str() {
                                            "perm" => (AMBER_BG, AMBER),
                                            "gem" => (BLUE_SOFT, BLUE),
                                            "asc" => (
                                                Color32::from_rgb(0xf3, 0xe8, 0xff),
                                                Color32::from_rgb(0x7e, 0x22, 0xce),
                                            ),
                                            "craft" => (GREEN_BG, GREEN_TEXT),
                                            _ => (BG_SOFT, TEXT_MUTED),
                                        };
                                        pill(ui, &tag.t, bg, BORDER, fg, 10.0);
                                    }
                                });
                            }
                        });
                    if scroll_target.as_deref() == Some(z.id.as_str()) {
                        resp.response.scroll_to_me(Some(Align::Center));
                    }
                    ui.add_space(6.0);
                }
            });
        if done_changed {
            save_campaign_done(&self.done_steps);
        }
    }

    fn draw_modals(&mut self, ctx: &egui::Context) {
        if self.log_modal_open {
            let mut open = true;
            egui::Window::new("poe2zh — 完整终端输出")
                .id(Id::unique("expanded_log_modal"))
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .default_size(Vec2::new(820.0, 520.0))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("共 {} 行输出", self.logs.len()))
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_btn(ui, IconKind::Collapse, "收起").clicked() {
                                self.log_modal_open = false;
                            }
                            if icon_btn(ui, IconKind::Copy, "复制全部日志").clicked() {
                                self.copy_logs(ctx);
                            }
                        });
                    });
                    ui.add_space(4.0);
                    Frame::new()
                        .fill(BG_SOFT)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ScrollArea::vertical()
                                .id_salt("modal_log_scroll")
                                .max_height(430.0)
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    for line in &self.logs {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(line)
                                                    .family(FontFamily::Monospace)
                                                    .size(11.5)
                                                    .color(log_color(line)),
                                            )
                                            .wrap()
                                            .selectable(true),
                                        );
                                    }
                                });
                        });
                });
            if !open {
                self.log_modal_open = false;
            }
        }

        if self.help_open {
            let mut open = true;
            egui::Window::new("使用说明")
                .id(Id::unique("help_modal"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .default_size(Vec2::new(480.0, 320.0))
                .show(ctx, |ui| {
                    for (title, body) in [
                        (
                            "1. 一键汉化 / 还原",
                            "支持 Steam 版与官网独立版。首次汉化会自动备份原版索引与目标分包（Steam 仅约 145 MB），并执行兼容性预检与 SHA-256 核对。",
                        ),
                        (
                            "2. Tab 地图参数",
                            "「地形」对应 minimap_geometry_alpha（障碍物填充，推荐 0.15）；「地图」对应 minimap_walkability_alpha（可行走轮廓线，推荐 1）。需完全退出游戏后应用。",
                        ),
                        (
                            "3. 物品过滤器",
                            "一键下载 NeverSink 官方最新过滤器并自动适配游戏当前语言（简中/繁中）。",
                        ),
                        (
                            "4. 剧情助手",
                            "只读解析 Cache/Logs/Client.txt 的进图记录，自动高亮当前区域与永久奖励，不会注入或改动游戏。",
                        ),
                        (
                            "5. 原生 Rust 架构说明",
                            "GUI、Oodle 解压（static C++ FFI）、OpenCC 繁转简、补丁生成与校验、过滤器翻译全部由 Rust 原生编译完成，无需 Python 或命令行开发者工具。",
                        ),
                    ] {
                        ui.label(
                            RichText::new(title)
                                .family(font_semibold())
                                .size(12.5)
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(RichText::new(body).size(11.5).color(TEXT_SECONDARY));
                        ui.add_space(6.0);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if primary_btn(ui, "知道了", true, Vec2::new(82.0, 28.0)).clicked() {
                            self.help_open = false;
                        }
                    });
                });
            if !open {
                self.help_open = false;
            }
        }

        if self.update_open {
            let mut open = true;
            egui::Window::new("检查更新")
                .id(Id::unique("update_modal"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .default_size(Vec2::new(420.0, 220.0))
                .show(ctx, |ui| {
                    if self.update_loading {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(16.0).color(BLUE));
                            ui.label("正在检查 GitHub 最新 Release…");
                        });
                    } else if !self.update_err.is_empty() {
                        ui.label(RichText::new(&self.update_err).color(RED));
                    } else if let Some(u) = self.update_info.clone() {
                        ui.label(format!("当前版本：v{}", u.current));
                        if u.no_release {
                            ui.label(RichText::new("仓库尚未发布正式 Release。").color(TEXT_MUTED));
                        } else {
                            ui.label(
                                RichText::new(format!(
                                    "最新版本：v{}{}",
                                    u.latest,
                                    if u.date.is_empty() {
                                        String::new()
                                    } else {
                                        format!("（{}）", u.date)
                                    }
                                ))
                                .color(if u.newer { GREEN_TEXT } else { TEXT_PRIMARY }),
                            );
                            if !u.notes.is_empty() {
                                ui.add_space(4.0);
                                ScrollArea::vertical().max_height(130.0).show(ui, |ui| {
                                    ui.label(
                                        RichText::new(&u.notes).size(11.5).color(TEXT_SECONDARY),
                                    );
                                });
                            }
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                if !u.dmg.is_empty()
                                    && primary_btn(ui, "下载 DMG", true, Vec2::new(96.0, 28.0))
                                        .clicked()
                                {
                                    if let Err(e) = open_repo_url(&u.dmg) {
                                        self.push_log(format!("❌ {}", e));
                                    }
                                }
                                if secondary_btn(ui, "打开 Release 页", true, Vec2::new(118.0, 28.0))
                                    .clicked()
                                {
                                    if let Err(e) = open_repo_url(&u.url) {
                                        self.push_log(format!("❌ {}", e));
                                    }
                                }
                            });
                        }
                    }
                });
            if !open {
                self.update_open = false;
            }
        }
    }
}

impl eframe::App for HelperApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.drain_events();
        self.maybe_poll();
        let ctx = ui.ctx().clone();
        if self.busy || self.tab == Tab::Campaign {
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(BG_APP)
                    .inner_margin(Margin::symmetric(14, 10)),
            )
            .show(ui, |ui| {
                self.draw_top_bar(ui);
                ui.add_space(7.0);

                if self.tab != Tab::Campaign {
                    self.draw_terminal_bar(ui);
                    ui.add_space(7.0);
                }

                if self.watch.needs_repatch {
                    self.draw_watch_banner(ui);
                    ui.add_space(7.0);
                }

                match self.tab {
                    Tab::Dashboard => self.draw_dashboard(ui),
                    Tab::Filters => self.draw_filters(ui),
                    Tab::Campaign => self.draw_campaign(ui),
                }
            });

        self.draw_modals(&ctx);
    }
}

// ── Custom centered native widgets ──

fn card_frame() -> Frame {
    Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(12, 10))
}

fn soft_divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [rect.left_center(), rect.right_center()],
        Stroke::new(1.0, BORDER),
    );
}

fn pill(ui: &mut Ui, text: &str, fill: Color32, border: Color32, fg: Color32, size: f32) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), FontId::new(size, font_medium()), fg);
    let desired = Vec2::new((galley.size().x + 14.0).max(40.0), 20.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(10), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::new(size, font_medium()),
        fg,
    );
}

#[allow(clippy::too_many_arguments)]
fn custom_btn(
    ui: &mut Ui,
    label: &str,
    enabled: bool,
    min_size: Vec2,
    fill: Color32,
    stroke: Stroke,
    fg: Color32,
    family: FontFamily,
    font_size: f32,
    radius: CornerRadius,
) -> Response {
    let font_id = FontId::new(font_size, family);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font_id.clone(), fg);
    let size = Vec2::new(
        min_size.x.max(galley.size().x + 16.0),
        min_size.y,
    );
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let bg = if enabled && resp.hovered() {
        if fill == BLUE {
            BLUE_HOVER
        } else {
            BG_TINT
        }
    } else {
        fill
    };
    let effective_stroke = if enabled && resp.hovered() && stroke != Stroke::NONE {
        Stroke::new(stroke.width, BLUE)
    } else {
        stroke
    };
    ui.painter().rect_filled(rect, radius, bg);
    if effective_stroke != Stroke::NONE {
        ui.painter()
            .rect_stroke(rect, radius, effective_stroke, StrokeKind::Inside);
    }
    ui.painter()
        .text(rect.center(), Align2::CENTER_CENTER, label, font_id, fg);
    resp
}

fn seg_btn(ui: &mut Ui, label: &str, active: bool, size: Vec2, active_fg: Color32) -> Response {
    let fill = if active { BG_CARD } else { Color32::TRANSPARENT };
    let stroke = if active {
        Stroke::new(1.0, BORDER)
    } else {
        Stroke::NONE
    };
    let fg = if active { active_fg } else { TEXT_SECONDARY };
    let family = if active {
        font_medium()
    } else {
        FontFamily::Proportional
    };
    custom_btn(
        ui,
        label,
        true,
        size,
        fill,
        stroke,
        fg,
        family,
        12.0,
        CornerRadius::same(6),
    )
}

fn dropdown_btn(ui: &mut Ui, label: &str, size: Vec2) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if resp.hovered() { BG_TINT } else { BG_CARD };
    let border = if resp.hovered() { BLUE } else { BORDER_STRONG };
    ui.painter().rect_filled(rect, CornerRadius::same(7), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(7),
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    let fg = TEXT_PRIMARY;
    let center = rect.center();
    ui.painter().text(
        Pos2::new(center.x - 6.0, center.y),
        Align2::CENTER_CENTER,
        label,
        FontId::new(12.0, font_medium()),
        fg,
    );
    let cx = center.x + 15.0;
    let cy = center.y + 0.5;
    let s = Stroke::new(1.3, TEXT_SECONDARY);
    ui.painter()
        .line_segment([Pos2::new(cx - 3.2, cy - 1.5), Pos2::new(cx, cy + 1.8)], s);
    ui.painter()
        .line_segment([Pos2::new(cx, cy + 1.8), Pos2::new(cx + 3.2, cy - 1.5)], s);
    resp
}

fn primary_btn(ui: &mut Ui, label: &str, enabled: bool, size: Vec2) -> Response {
    let fill = if enabled {
        BLUE
    } else {
        Color32::from_rgb(0x93, 0xb4, 0xf6)
    };
    custom_btn(
        ui,
        label,
        enabled,
        size,
        fill,
        Stroke::NONE,
        Color32::WHITE,
        font_semibold(),
        12.5,
        CornerRadius::same(8),
    )
}

fn secondary_btn(ui: &mut Ui, label: &str, enabled: bool, size: Vec2) -> Response {
    custom_btn(
        ui,
        label,
        enabled,
        size,
        BG_CARD,
        Stroke::new(1.0, BORDER_STRONG),
        if enabled { TEXT_PRIMARY } else { TEXT_MUTED },
        font_medium(),
        12.5,
        CornerRadius::same(8),
    )
}

fn small_btn(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    custom_btn(
        ui,
        label,
        enabled,
        Vec2::new(42.0, 24.0),
        BG_CARD,
        Stroke::new(1.0, BORDER_STRONG),
        if enabled { TEXT_PRIMARY } else { TEXT_MUTED },
        FontFamily::Proportional,
        11.5,
        CornerRadius::same(6),
    )
}

fn alpha_input(ui: &mut Ui, buf: &mut String) {
    ui.add(
        egui::TextEdit::singleline(buf)
            .desired_width(48.0)
            .font(FontId::new(12.0, FontFamily::Monospace))
            .align(Align2::CENTER_CENTER)
            .margin(Margin::symmetric(6, 4))
            .frame(
                Frame::new()
                    .fill(BG_SOFT)
                    .stroke(Stroke::new(1.0, BORDER_STRONG))
                    .corner_radius(CornerRadius::same(6)),
            ),
    );
}

fn toggle_tile(ui: &mut Ui, title: &str, sub: &str, on: bool, enabled: bool) -> bool {
    let desired = Vec2::new(ui.available_width(), 44.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let hovered = enabled && resp.hovered();
    let fill = if hovered { BG_TINT } else { BG_SOFT };
    let border = if hovered { BLUE } else { BORDER };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(9), fill);
    ui.painter()
        .rect_stroke(rect, CornerRadius::same(9), Stroke::new(1.0, border), StrokeKind::Inside);

    let text_col = if enabled { TEXT_PRIMARY } else { TEXT_MUTED };
    let sub_col = if enabled { TEXT_MUTED } else { TOGGLE_OFF };
    let max_text_right = rect.right() - 52.0;
    let clipped = ui.painter().with_clip_rect(Rect::from_min_max(
        rect.min,
        Pos2::new(max_text_right, rect.bottom()),
    ));
    clipped.text(
        Pos2::new(rect.left() + 10.0, rect.top() + 14.5),
        Align2::LEFT_CENTER,
        title,
        FontId::new(12.0, font_medium()),
        text_col,
    );
    clipped.text(
        Pos2::new(rect.left() + 10.0, rect.top() + 30.5),
        Align2::LEFT_CENTER,
        sub,
        FontId::new(10.0, FontFamily::Proportional),
        sub_col,
    );

    let sw_w = 34.0;
    let sw_h = 19.0;
    let sw_rect = Rect::from_center_size(
        Pos2::new(rect.right() - 10.0 - sw_w * 0.5, rect.center().y),
        Vec2::new(sw_w, sw_h),
    );
    let sw_fill = if on {
        if enabled {
            BLUE
        } else {
            Color32::from_rgb(0x93, 0xb4, 0xf6)
        }
    } else {
        TOGGLE_OFF
    };
    ui.painter()
        .rect_filled(sw_rect, CornerRadius::same(10), sw_fill);
    let knob_x = if on {
        sw_rect.right() - 9.5
    } else {
        sw_rect.left() + 9.5
    };
    ui.painter()
        .circle_filled(Pos2::new(knob_x, sw_rect.center().y), 7.0, BG_CARD);

    enabled && resp.clicked()
}

fn icon_btn(ui: &mut Ui, kind: IconKind, tip: &str) -> Response {
    let size = Vec2::new(26.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if resp.hovered() { BG_TINT } else { BG_CARD };
    let border = if resp.hovered() { BLUE } else { BORDER_STRONG };
    let fg = if resp.hovered() { BLUE } else { TEXT_SECONDARY };
    ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
    ui.painter()
        .rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, border), StrokeKind::Inside);

    let c = rect.center();
    let p = ui.painter();
    let s = Stroke::new(1.4, fg);
    match kind {
        IconKind::Refresh => {
            let r = 5.2f32;
            let n = 14;
            let a0 = -0.35f32;
            let a1 = 4.45f32;
            let mut prev = c + Vec2::new(a0.cos() * r, a0.sin() * r);
            for step in 1..=n {
                let t = step as f32 / n as f32;
                let a = a0 + (a1 - a0) * t;
                let pt = c + Vec2::new(a.cos() * r, a.sin() * r);
                p.line_segment([prev, pt], s);
                prev = pt;
            }
            let tip_pt = c + Vec2::new(a0.cos() * r, a0.sin() * r);
            p.line_segment([tip_pt, tip_pt + Vec2::new(-3.2, -1.0)], s);
            p.line_segment([tip_pt, tip_pt + Vec2::new(-0.5, -3.5)], s);
        }
        IconKind::Download => {
            p.line_segment([c + Vec2::new(0.0, -5.2), c + Vec2::new(0.0, 2.2)], s);
            p.line_segment([c + Vec2::new(-3.0, -0.5), c + Vec2::new(0.0, 2.5)], s);
            p.line_segment([c + Vec2::new(3.0, -0.5), c + Vec2::new(0.0, 2.5)], s);
            p.line_segment([c + Vec2::new(-5.0, 4.8), c + Vec2::new(5.0, 4.8)], s);
        }
        IconKind::Help => {
            p.text(
                c,
                Align2::CENTER_CENTER,
                "?",
                FontId::new(13.0, font_medium()),
                fg,
            );
        }
        IconKind::Diag => {
            let pts = [
                c + Vec2::new(-6.5, 0.5),
                c + Vec2::new(-3.0, 0.5),
                c + Vec2::new(-1.2, -4.5),
                c + Vec2::new(1.5, 4.5),
                c + Vec2::new(3.2, 0.5),
                c + Vec2::new(6.5, 0.5),
            ];
            for w in pts.windows(2) {
                p.line_segment([w[0], w[1]], s);
            }
        }
        IconKind::Cancel => {
            p.line_segment([c + Vec2::new(-4.0, -4.0), c + Vec2::new(4.0, 4.0)], s);
            p.line_segment([c + Vec2::new(4.0, -4.0), c + Vec2::new(-4.0, 4.0)], s);
        }
        IconKind::Copy => {
            p.rect_stroke(
                Rect::from_center_size(c + Vec2::new(1.5, 1.5), Vec2::new(7.5, 8.5)),
                CornerRadius::same(1),
                s,
                StrokeKind::Inside,
            );
            p.rect_stroke(
                Rect::from_center_size(c + Vec2::new(-2.0, -2.0), Vec2::new(7.5, 8.5)),
                CornerRadius::same(1),
                s,
                StrokeKind::Inside,
            );
        }
        IconKind::Expand => {
            p.line_segment([c + Vec2::new(-5.0, 5.0), c + Vec2::new(-1.0, 1.0)], s);
            p.line_segment([c + Vec2::new(-5.0, 5.0), c + Vec2::new(-1.5, 5.0)], s);
            p.line_segment([c + Vec2::new(-5.0, 5.0), c + Vec2::new(-5.0, 1.5)], s);
            p.line_segment([c + Vec2::new(5.0, -5.0), c + Vec2::new(1.0, -1.0)], s);
            p.line_segment([c + Vec2::new(5.0, -5.0), c + Vec2::new(1.5, -5.0)], s);
            p.line_segment([c + Vec2::new(5.0, -5.0), c + Vec2::new(5.0, -1.5)], s);
        }
        IconKind::Collapse => {
            p.line_segment([c + Vec2::new(-1.0, 1.0), c + Vec2::new(-5.0, 5.0)], s);
            p.line_segment([c + Vec2::new(-1.0, 1.0), c + Vec2::new(-4.0, 1.0)], s);
            p.line_segment([c + Vec2::new(-1.0, 1.0), c + Vec2::new(-1.0, 4.0)], s);
            p.line_segment([c + Vec2::new(1.0, -1.0), c + Vec2::new(5.0, -5.0)], s);
            p.line_segment([c + Vec2::new(1.0, -1.0), c + Vec2::new(4.0, -1.0)], s);
            p.line_segment([c + Vec2::new(1.0, -1.0), c + Vec2::new(1.0, -4.0)], s);
        }
    }
    resp.on_hover_text(tip)
}

fn log_color(line: &str) -> Color32 {
    if line.starts_with('❌') || line.contains("OVERALL: FAIL") {
        RED
    } else if line.starts_with("⚠️") {
        AMBER
    } else if line.starts_with('✅') || line.contains("OVERALL: PASS") {
        GREEN_TEXT
    } else if line.starts_with('$') || line.starts_with('›') {
        BLUE
    } else {
        TEXT_SECONDARY
    }
}

fn shorten_path(path: &str, max_chars: usize) -> String {
    if path.is_empty() {
        return "（未设置）".to_string();
    }
    let count = path.chars().count();
    if count <= max_chars {
        return path.to_string();
    }
    let head: String = path.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", head)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_pingfang_sc_faces() {
        if let Some(p) = find_pingfang_ttc() {
            let bytes = std::fs::read(p).unwrap();
            let names = parse_ttc_postscript_names(&bytes);
            assert!(names.contains_key("PingFangSC-Regular"));
            assert!(names.contains_key("PingFangSC-Medium"));
            assert!(names.contains_key("PingFangSC-Semibold"));
        }
    }
}
