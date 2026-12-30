use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

use async_channel::Sender;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::{DialogEntrance, DialogFooter};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::scroll::{ScrollableElement as _, Scrollbar, ScrollbarMode};
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab as UiTab, TabBar};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Disableable as _, FocusableExt as _, Icon, IconName,
    IndexPath, Sizable as _,
    Theme, ThemeMode, TitleBar, WindowExt as _,
};
use gpui_kit::{
    div, hsla, prelude::FluentBuilder as _, px, relative, rgb, transparent_black, Anchor,
    AnyElement, App, AppContext as _, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable,
    Hsla, InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled, WeakEntity, Window,
};

use crate::backend::{
    self, build_app_info, detect_game, diagnose_logs, game_running, game_ver_cached,
    game_ver_refresh,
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
    ns_version_info, open_filters_dir, translate_filter, FilterItem, NeverSinkVersionInfo,
    NS_TIERS,
};
use crate::fullmap::{fullmap_applied, set_full_map};
use crate::marker_size::{marker_enlarged, set_marker_size};
use crate::ini::{
    apply_ini_preset, get_game_ini, set_bilingual, set_ini_toggle, set_map_alpha, set_map_clear,
    set_perf_overlay, set_qol_enhanced, GameIniInfo,
};
use crate::updater::{check_update, open_repo_url, UpdateInfo};

gpui_kit::actions!(
    poe2zh_menu,
    [
        OpenTrade,
        OpenPoe2Db,
        OpenFilterBlade,
        OpenMaxroll,
        OpenPrefs
    ]
);

#[inline]
fn hex(v: u32) -> Hsla {
    rgb(v).into()
}

// Pale blue-white palette matching the design system
const BG_APP: u32 = 0xf3f7fc;
const BG_CARD: u32 = 0xffffff;
const BG_SOFT: u32 = 0xf4f8fd;
const BG_TINT: u32 = 0xeaf2fc;
const BORDER_HEX: u32 = 0xdfeaf6;
const BORDER_STRONG_HEX: u32 = 0xc6d8ee;

const TEXT_PRIMARY_HEX: u32 = 0x0f172a;
const TEXT_SECONDARY_HEX: u32 = 0x475569;
const TEXT_MUTED_HEX: u32 = 0x64748b;

const BLUE_HEX: u32 = 0x2563eb;
const BLUE_HOVER_HEX: u32 = 0x1d4ed8;
const BLUE_ACTIVE_HEX: u32 = 0x1e40af;
const BLUE_SOFT_HEX: u32 = 0xdbeafe;
const STEAM_BG_HEX: u32 = 0xe0f2fe;
const STEAM_TEXT_HEX: u32 = 0x0369a1;
const STEAM_BORDER_HEX: u32 = 0xbae6fd;

const GREEN_HEX: u32 = 0x16a34a;
const GREEN_TEXT_HEX: u32 = 0x15803d;
const GREEN_BG_HEX: u32 = 0xdcfce7;
const GREEN_BORDER_HEX: u32 = 0xbbf7d0;

const AMBER_HEX: u32 = 0xb45309;
const AMBER_BG_HEX: u32 = 0xfffbeb;
const AMBER_BORDER_HEX: u32 = 0xfde68a;

const ORANGE_HEX: u32 = 0xc2410c;
const ORANGE_BG_HEX: u32 = 0xffedd5;
const ORANGE_BORDER_HEX: u32 = 0xfdba74;

const RED_HEX: u32 = 0xdc2626;
const PURPLE_BG_HEX: u32 = 0xf3e8ff;
const PURPLE_TEXT_HEX: u32 = 0x7e22ce;

pub fn apply_pale_blue_theme(cx: &mut App) {
    Theme::update(cx, |t| {
        t.mode = ThemeMode::Light;
        t.radius = px(8.0);
        t.radius_lg = px(12.0);
        t.font_size = px(14.5);
        t.mono_font_size = px(13.0);
        t.shadow = true;
        t.scrollbar_mode = ScrollbarMode::Scrolling;

        t.colors.background = hex(BG_APP);
        t.colors.foreground = hex(TEXT_PRIMARY_HEX);
        t.colors.border = hex(BORDER_HEX);
        t.colors.input = hex(BORDER_STRONG_HEX);
        t.colors.ring = hex(BLUE_HEX);
        t.colors.muted = hex(BG_TINT);
        t.colors.muted_foreground = hex(TEXT_MUTED_HEX);
        t.colors.accent = hex(BG_TINT);
        t.colors.accent_foreground = hex(TEXT_PRIMARY_HEX);

        t.colors.primary = hex(BLUE_HEX);
        t.colors.primary_hover = hex(BLUE_HOVER_HEX);
        t.colors.primary_active = hex(BLUE_ACTIVE_HEX);
        t.colors.primary_foreground = hex(0xffffff);
        t.colors.button_primary = hex(BLUE_HEX);
        t.colors.button_primary_hover = hex(BLUE_HOVER_HEX);
        t.colors.button_primary_active = hex(BLUE_ACTIVE_HEX);
        t.colors.button_primary_foreground = hex(0xffffff);

        t.colors.secondary = hex(BG_CARD);
        t.colors.secondary_hover = hex(BG_SOFT);
        t.colors.secondary_active = hex(BG_TINT);
        t.colors.secondary_foreground = hex(TEXT_PRIMARY_HEX);
        t.colors.button = hex(BG_CARD);
        t.colors.button_hover = hex(BG_SOFT);
        t.colors.button_active = hex(BG_TINT);
        t.colors.button_foreground = hex(TEXT_PRIMARY_HEX);
        t.colors.button_secondary = hex(BG_CARD);
        t.colors.button_secondary_hover = hex(BG_SOFT);
        t.colors.button_secondary_active = hex(BG_TINT);
        t.colors.button_secondary_foreground = hex(TEXT_PRIMARY_HEX);

        t.colors.popover = hex(BG_CARD);
        t.colors.popover_foreground = hex(TEXT_PRIMARY_HEX);
        t.colors.group_box = hex(BG_CARD);
        t.colors.group_box_foreground = hex(TEXT_PRIMARY_HEX);

        t.colors.list = hex(BG_CARD);
        t.colors.list_hover = hex(BG_TINT);
        t.colors.list_active = hex(BLUE_SOFT_HEX);
        t.colors.list_active_border = hex(BLUE_HEX);

        t.colors.tab_bar = hex(BG_TINT);
        t.colors.tab_bar_segmented = hex(BG_TINT);
        t.colors.tab = transparent_black();
        t.colors.tab_active = hex(BG_CARD);
        t.colors.tab_foreground = hex(TEXT_SECONDARY_HEX);
        t.colors.tab_active_foreground = hex(TEXT_PRIMARY_HEX);

        t.colors.title_bar = hex(BG_APP);
        t.colors.title_bar_border = hex(BORDER_HEX);

        t.colors.switch = hex(BORDER_STRONG_HEX);
        t.colors.switch_thumb = hex(BG_CARD);

        t.colors.success = hex(GREEN_HEX);
        t.colors.success_foreground = hex(0xffffff);
        t.colors.warning = hex(0xd97706);
        t.colors.warning_foreground = hex(0xffffff);
        t.colors.danger = hex(RED_HEX);
        t.colors.danger_foreground = hex(0xffffff);
        t.colors.info = hex(BLUE_HEX);
        t.colors.info_foreground = hex(0xffffff);

        t.colors.scrollbar = transparent_black();
        t.colors.scrollbar_thumb = hsla(215.0 / 360.0, 0.16, 0.45, 0.26);
        t.colors.scrollbar_thumb_hover = hsla(215.0 / 360.0, 0.18, 0.38, 0.48);
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NavTab {
    Dashboard,
    Filters,
    Campaign,
    Compat,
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
    FullMapLoaded {
        applied: bool,
        msg: Option<String>,
    },
    MarkerLoaded {
        applied: bool,
        msg: Option<String>,
    },
    Task(TaskEvent),
    UpdateChecked(Result<UpdateInfo, String>),
    FilterOpDone {
        msg: Result<String, String>,
        filters: Vec<FilterItem>,
        ns_ver: Option<NeverSinkVersionInfo>,
    },
    CopyExpired,
}

struct LogDialogView {
    app: WeakEntity<HelperApp>,
    scroll_handle: ScrollHandle,
}

impl Render for LogDialogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app) = self.app.upgrade() else {
            return div().into_any_element();
        };
        let state = app.read(cx);
        let logs = state.logs.clone();
        let line_count = logs.len();
        let run_secs = if let Some(t0) = state.task_started {
            Some(t0.elapsed().as_secs_f64())
        } else {
            state.task_elapsed
        };
        let run_text = if let Some(secs) = run_secs {
            let whole = secs as u64;
            let label = if state.task_started.is_some() {
                "已运行"
            } else {
                "耗时"
            };
            let body = if whole >= 60 {
                format!("{}分{:02}秒", whole / 60, whole % 60)
            } else {
                format!("{secs:.1}秒")
            };
            format!(" · {label} {body}")
        } else {
            String::new()
        };

        v_flex()
            .gap_2()
            .w_full()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(hex(TEXT_MUTED_HEX))
                            .child(format!("共 {line_count} 行输出{run_text}")),
                    )
                    .child(
                        Button::new("modal-copy-btn")
                            .h(px(32.0))
                            .px_3()
                            .rounded(px(7.0))
                            .outline()
                            .icon(Icon::new(IconName::Copy).small())
                            .label("复制日志")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(app) = this.app.upgrade() {
                                    app.update(cx, |app, cx| app.copy_logs(cx));
                                }
                            })),
                    ),
            )
            .child(
                div()
                    .h(px(380.0))
                    .w_full()
                    .bg(hex(BG_TINT))
                    .border_1()
                    .border_color(hex(BORDER_HEX))
                    .rounded(px(8.0))
                    .overflow_hidden()
                    .child(scroll_box(
                        "log-modal-scroll",
                        &self.scroll_handle,
                        v_flex()
                            .p_3()
                            .gap(px(4.0))
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(13.0))
                            .line_height(relative(1.6))
                            .children(logs.into_iter().map(|line| {
                                let col = log_color(&line);
                                div().text_color(col).child(line)
                            })),
                    )),
            )
            .into_any_element()
    }
}

struct UpdateDialogView {
    app: WeakEntity<HelperApp>,
}

impl Render for UpdateDialogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app) = self.app.upgrade() else {
            return div().into_any_element();
        };
        let state = app.read(cx);
        let loading = state.update_loading;
        let err = state.update_err.clone();
        let info = state.update_info.clone();

        v_flex()
            .gap_3()
            .w_full()
            .map(|el| {
                if loading {
                    el.child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .py_4()
                            .child(Spinner::new().small())
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(hex(TEXT_SECONDARY_HEX))
                                    .child("正在检查 GitHub 最新 Release…"),
                            ),
                    )
                } else if !err.is_empty() {
                    el.child(div().text_sm().text_color(hex(RED_HEX)).child(err))
                } else if let Some(u) = info {
                    el.child(
                        div()
                            .text_sm()
                            .text_color(hex(TEXT_PRIMARY_HEX))
                            .child(format!("当前版本：v{} · 哈希 {}", u.current, u.current_hash)),
                    )
                    .when(u.no_release, |el| {
                        el.child(
                            div()
                                .text_sm()
                                .text_color(hex(TEXT_MUTED_HEX))
                                .child("还没有发布 Rust 版本。"),
                        )
                    })
                    .when(!u.no_release, |el| {
                        let date_part = if u.date.is_empty() {
                            String::new()
                        } else {
                            format!("（{}）", u.date)
                        };
                        let dmg = u.dmg.clone();
                        let url = u.url.clone();
                        let same = u.current_hash == u.latest_hash;
                        el.child(
                            div()
                                .text_sm()
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .text_color(if u.newer {
                                    hex(GREEN_TEXT_HEX)
                                } else {
                                    hex(TEXT_PRIMARY_HEX)
                                })
                                .child(format!(
                                    "最新版本：v{}{} · 哈希 {}",
                                    u.latest, date_part, u.latest_hash
                                )),
                        )
                        .when(same, |el| {
                            el.child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .text_color(hex(GREEN_TEXT_HEX))
                                    .child("已是最新版本"),
                            )
                        })
                        .when(!same && !u.notes.is_empty(), |el| {
                            el.child(
                                div()
                                    .max_h(px(160.0))
                                    .w_full()
                                    .bg(hex(BG_SOFT))
                                    .border_1()
                                    .border_color(hex(BORDER_HEX))
                                    .rounded(px(8.0))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .id("update-notes-scroll")
                                            .size_full()
                                            .overflow_y_scrollbar()
                                            .child(
                                                div()
                                                    .p(px(10.0))
                                                    .text_size(px(13.0))
                                                    .line_height(relative(1.6))
                                                    .text_color(hex(TEXT_SECONDARY_HEX))
                                                    .child(u.notes.clone()),
                                            ),
                                    ),
                            )
                        })
                        .when(!same, |el| {
                            el.child(
                            h_flex()
                                .gap_2()
                                .pt_1()
                                .when(!dmg.is_empty(), |el| {
                                    el.child(
                                        Button::new("dl-dmg-btn")
                                            .h(px(32.0))
                                            .px(px(14.0))
                                            .rounded(px(8.0))
                                            .primary()
                                            .label("下载 DMG")
                                            .on_click({
                                                let app = self.app.clone();
                                                move |_, _, cx| {
                                                    if let Err(e) = open_repo_url(&dmg) {
                                                        if let Some(a) = app.upgrade() {
                                                            a.update(cx, |a, cx| {
                                                                a.push_log(format!("❌ {}", e));
                                                                cx.notify();
                                                            });
                                                        }
                                                    }
                                                }
                                            }),
                                    )
                                })
                                .child(
                                    Button::new("open-rel-btn")
                                        .h(px(32.0))
                                        .px(px(14.0))
                                        .rounded(px(8.0))
                                        .outline()
                                        .label("打开 Release 页")
                                        .on_click({
                                            let app = self.app.clone();
                                            move |_, _, cx| {
                                                if let Err(e) = open_repo_url(&url) {
                                                    if let Some(a) = app.upgrade() {
                                                        a.update(cx, |a, cx| {
                                                            a.push_log(format!("❌ {}", e));
                                                            cx.notify();
                                                        });
                                                    }
                                                }
                                            }
                                        }),
                                ),
                            )
                        })
                    })
                } else {
                    el
                }
            })
            .into_any_element()
    }
}

pub struct HelperApp {
    focus_handle: FocusHandle,
    tx: Sender<UiEvent>,

    tab: NavTab,
    game_path: PathBuf,
    info: AppInfo,
    game_ver: GameVer,
    ver_loading: bool,
    watch: WatchStatus,
    ini: GameIniInfo,
    fullmap_on: bool,
    fullmap_busy: bool,
    marker_on: bool,
    marker_busy: bool,
    opts: PatchOpts,
    target_sc: bool,

    // Map alpha TextInput entities
    geo_input: Entity<InputState>,
    walk_input: Entity<InputState>,
    pending_ini_sync: Option<(String, String)>,

    // Logs / Task state
    logs: Vec<String>,
    busy: bool,
    task_name: String,
    task_started: Option<Instant>,
    task_elapsed: Option<f64>,
    cancellable: bool,
    cancel_flag: Option<Arc<AtomicBool>>,
    term_scroll: ScrollHandle,
    copy_feedback_until: Option<Instant>,

    // Filters state
    filters: Vec<FilterItem>,
    filter_busy: bool,
    ns_tier_idx: usize,
    ns_select: Entity<SelectState<Vec<SharedString>>>,
    ns_ver: NeverSinkVersionInfo,

    // Campaign state
    campaign: CampaignData,
    selected_act: u32,
    only_perm: bool,
    only_main: bool,
    follow_zone: bool,
    zone: ZoneInfo,
    done_steps: HashSet<String>,
    campaign_scroll: ScrollHandle,
    pending_scroll_zone: Option<String>,

    // Reactive dialog bodies & update info
    update_loading: bool,
    update_info: Option<UpdateInfo>,
    update_err: String,
    log_dialog_view: Entity<LogDialogView>,
    update_dialog_view: Entity<UpdateDialogView>,
}

impl Focusable for HelperApp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl HelperApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let cfg = load_app_config();
        let initial_path = if !cfg.path.is_empty() {
            PathBuf::from(&cfg.path)
        } else {
            detect_game()
        };
        let ini = get_game_ini(&initial_path);
        let init_geo = if ini.map_geo_alpha.is_empty() {
            "0.15".to_string()
        } else {
            ini.map_geo_alpha.clone()
        };
        let init_walk = if ini.map_walk_alpha.is_empty() {
            "1".to_string()
        } else {
            ini.map_walk_alpha.clone()
        };

        let geo_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("0.15")
                .default_value(init_geo)
        });
        let walk_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("1")
                .default_value(init_walk)
        });

        let tier_labels: Vec<SharedString> = NS_TIERS
            .iter()
            .map(|(_, l)| SharedString::from(*l))
            .collect();
        let ns_select =
            cx.new(|cx| SelectState::new(tier_labels, Some(IndexPath::new(1)), window, cx));

        let weak = cx.entity().downgrade();
        let log_dialog_view = cx.new(|_| LogDialogView {
            app: weak.clone(),
            scroll_handle: ScrollHandle::new(),
        });
        let update_dialog_view = cx.new(|_| UpdateDialogView { app: weak });

        let (tx, rx) = async_channel::unbounded();
        let campaign = load_campaign_data();
        let done_steps = load_campaign_done();
        let ns_ver = ns_version_info(&cfg);

        // Event receiver loop on GPUI foreground executor
        cx.spawn(async move |this, cx| {
            while let Ok(ev) = rx.recv().await {
                let alive = this.update(cx, |app, cx| {
                    app.handle_event(ev, cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        // Background poll loop (client zone + game running check)
        let tx_poll = tx.clone();
        cx.spawn(async move |this, cx| {
            let mut tick: u64 = 0;
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                tick = tick.wrapping_add(1);
                let poll_info = this.read_with(cx, |app, _| {
                    (
                        app.tab == NavTab::Campaign && app.follow_zone,
                        app.busy,
                        app.game_path.clone(),
                    )
                });
                let Ok((should_zone, busy, game_path)) = poll_info else {
                    break;
                };
                if should_zone && tick % 2 == 0 && valid_game(&game_path) {
                    let g = game_path.clone();
                    let tx_z = tx_poll.clone();
                    std::thread::spawn(move || {
                        let z = get_current_zone(&g);
                        let _ = tx_z.send_blocking(UiEvent::ZoneLoaded(z));
                    });
                }
                if !busy && tick % 3 == 0 {
                    let running = backend::game_running();
                    let _ = this.update(cx, |app, cx| {
                        if app.info.running != running || app.ini.running != running {
                            app.info.running = running;
                            app.ini.running = running;
                            cx.notify();
                        }
                    });
                }
            }
        })
        .detach();

        let app = Self {
            focus_handle: cx.focus_handle(),
            tx,
            tab: NavTab::Dashboard,
            game_path: initial_path,
            info: AppInfo::default(),
            game_ver: GameVer::default(),
            ver_loading: true,
            watch: WatchStatus::default(),
            ini,
            fullmap_on: false,
            fullmap_busy: true,
            marker_on: true,
            marker_busy: true,
            opts: cfg.opts,
            target_sc: cfg.last_lang != "zh",
            geo_input,
            walk_input,
            pending_ini_sync: None,
            logs: vec!["$ 正在加载游戏与版本信息……".to_string()],
            busy: false,
            task_name: String::new(),
            task_started: None,
            task_elapsed: None,
            cancellable: false,
            cancel_flag: None,
            term_scroll: ScrollHandle::new(),
            copy_feedback_until: None,
            filters: Vec::new(),
            filter_busy: false,
            ns_tier_idx: 1,
            ns_select,
            ns_ver,
            campaign,
            selected_act: 1,
            only_perm: false,
            only_main: false,
            follow_zone: true,
            zone: ZoneInfo::default(),
            done_steps,
            campaign_scroll: ScrollHandle::new(),
            pending_scroll_zone: None,
            update_loading: false,
            update_info: None,
            update_err: String::new(),
            log_dialog_view,
            update_dialog_view,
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
        self.term_scroll.scroll_to_bottom();
    }

    fn notify_dialogs(&self, cx: &mut Context<Self>) {
        self.log_dialog_view.update(cx, |v, cx| {
            v.scroll_handle.scroll_to_bottom();
            cx.notify();
        });
        self.update_dialog_view.update(cx, |_, cx| cx.notify());
    }

    fn handle_event(&mut self, ev: UiEvent, cx: &mut Context<Self>) {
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
                    if !info.valid {
                        self.push_log("⚠️ 未自动识别到游戏目录，请点击「更改」手动选择。");
                    }
                }
                self.info = info;
                if !ini.map_geo_alpha.is_empty() || !ini.map_walk_alpha.is_empty() {
                    self.pending_ini_sync =
                        Some((ini.map_geo_alpha.clone(), ini.map_walk_alpha.clone()));
                }
                self.ini = ini;
                self.filters = filters;
                let zone_changed = zone.area_id != self.zone.area_id || zone.name != self.zone.name;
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
                if !ini.map_geo_alpha.is_empty() || !ini.map_walk_alpha.is_empty() {
                    self.pending_ini_sync =
                        Some((ini.map_geo_alpha.clone(), ini.map_walk_alpha.clone()));
                }
                self.ini = ini;
                self.push_log(msg);
            }
            UiEvent::FullMapLoaded { applied, msg } => {
                self.fullmap_busy = false;
                self.fullmap_on = applied;
                if let Some(m) = msg {
                    self.push_log(m);
                }
            }
            UiEvent::MarkerLoaded { applied, msg } => {
                self.marker_busy = false;
                self.marker_on = applied;
                if let Some(m) = msg {
                    self.push_log(m);
                }
            }
            UiEvent::Task(tev) => match tev {
                TaskEvent::Line(l) => self.push_log(l),
                TaskEvent::Cancellable(c) => self.cancellable = c,
                TaskEvent::Finished { done_state } => {
                    if let Some(t0) = self.task_started.take() {
                        self.task_elapsed = Some(t0.elapsed().as_secs_f64());
                    }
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
            UiEvent::CopyExpired => {}
        }
        self.notify_dialogs(cx);
        cx.notify();
    }

    fn spawn_initial_load(&self) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let g = detect_game();
            let info = build_app_info(&g, None);
            let ini = get_game_ini(&g);
            let filters = list_filters(&g).unwrap_or_default();
            let zone = get_current_zone(&g);
            let watch = watch_status(&g, &info.state);
            let cached_gv = game_ver_cached(&g);
            let _ = tx.send_blocking(UiEvent::InfoLoaded {
                info,
                ini,
                filters,
                zone,
                watch,
                cached_gv,
            });
            if valid_game(&g) {
                let gv = game_ver_refresh(&g, false);
                let _ = tx.send_blocking(UiEvent::GameVerLoaded(gv));
            }
            let applied = fullmap_applied(&g);
            let _ = tx.send_blocking(UiEvent::FullMapLoaded { applied, msg: None });
            let (marker, marker_msg) = Self::sync_marker(&g);
            let _ = tx.send_blocking(UiEvent::MarkerLoaded {
                applied: marker,
                msg: marker_msg,
            });
            let ns = neversink_version();
            let _ = tx.send_blocking(UiEvent::NsVerLoaded(ns));
        });
    }

    fn spawn_refresh(&mut self, force_ver: bool) {
        if self.busy {
            return;
        }
        self.ver_loading = true;
        self.fullmap_busy = true;
        self.marker_busy = true;
        let g = self.game_path.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let g = if valid_game(&g) { g } else { detect_game() };
            let info = build_app_info(&g, None);
            let ini = get_game_ini(&g);
            let filters = list_filters(&g).unwrap_or_default();
            let zone = get_current_zone(&g);
            let watch = watch_status(&g, &info.state);
            let cached_gv = game_ver_cached(&g);
            let _ = tx.send_blocking(UiEvent::InfoLoaded {
                info,
                ini,
                filters,
                zone,
                watch,
                cached_gv,
            });
            if valid_game(&g) {
                let gv = game_ver_refresh(&g, force_ver);
                let _ = tx.send_blocking(UiEvent::GameVerLoaded(gv));
            }
            let applied = fullmap_applied(&g);
            let _ = tx.send_blocking(UiEvent::FullMapLoaded { applied, msg: None });
            let (marker, marker_msg) = Self::sync_marker(&g);
            let _ = tx.send_blocking(UiEvent::MarkerLoaded {
                applied: marker,
                msg: marker_msg,
            });
        });
    }

    fn sync_marker(game: &Path) -> (bool, Option<String>) {
        if !valid_game(game) || game_running() {
            return (marker_enlarged(game), None);
        }
        let want = load_app_config().marker_size;
        match set_marker_size(game, want) {
            Ok(m) => (want, if m.contains("已经是") { None } else { Some(m) }),
            Err(e) => (marker_enlarged(game), Some(format!("❌ {e}"))),
        }
    }

    fn run_marker(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.marker_busy {
            return;
        }
        let mut cfg = load_app_config();
        cfg.marker_size = on;
        let _ = save_app_config(&cfg);
        self.marker_busy = true;
        self.push_log(if on {
            "$ 正在放大个人定位……"
        } else {
            "$ 正在还原个人定位大小……"
        });
        cx.notify();
        let g = self.game_path.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let (applied, msg) = match set_marker_size(&g, on) {
                Ok(m) => (on, m),
                Err(e) => (marker_enlarged(&g), format!("❌ {e}")),
            };
            let _ = tx.send_blocking(UiEvent::MarkerLoaded {
                applied,
                msg: Some(msg),
            });
        });
    }

    fn confirm_fullmap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let weak_ok = weak.clone();
            dialog
                .title("开启全图")
                .width(px(460.0))
                .centered()
                .overlay_closable(true)
                .child(
                    div()
                        .text_size(px(14.0))
                        .line_height(relative(1.6))
                        .text_color(hex(TEXT_SECONDARY_HEX))
                        .child("开启全图会修改游戏小地图着色器，并清除对应 Metal 缓存。可能不符合 GGG 服务条款，有账号风险。确定开启？"),
                )
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("fullmap-cancel")
                                .outline()
                                .h(px(32.0))
                                .px(px(14.0))
                                .rounded(px(8.0))
                                .label("取消")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("fullmap-ok")
                                .primary()
                                .h(px(32.0))
                                .px(px(14.0))
                                .rounded(px(8.0))
                                .label("确定开启")
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    if let Some(app) = weak_ok.upgrade() {
                                        app.update(cx, |this, cx| this.run_fullmap(true, cx));
                                    }
                                }),
                        ),
                )
        });
    }

    fn run_fullmap(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.fullmap_busy {
            return;
        }
        self.fullmap_busy = true;
        self.push_log(if on {
            "$ 正在开启全图……"
        } else {
            "$ 正在关闭全图……"
        });
        cx.notify();
        let g = self.game_path.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let (applied, msg) = match set_full_map(&g, on) {
                Ok(m) => (on, m),
                Err(e) => (fullmap_applied(&g), format!("❌ {e}")),
            };
            let _ = tx.send_blocking(UiEvent::FullMapLoaded {
                applied,
                msg: Some(msg),
            });
        });
    }

    fn spawn_refresh_after_task(&self, g: PathBuf, done_state: String) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let cached = if done_state.is_empty() {
                None
            } else {
                Some((done_state, String::new()))
            };
            let info = build_app_info(&g, cached);
            let watch = watch_status(&g, &info.state);
            let _ = tx.send_blocking(UiEvent::StateRefreshed { info, watch });
        });
    }

    fn start_localize(&mut self, sc: bool, cx: &mut Context<Self>) {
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
        self.task_started = Some(Instant::now());
        self.task_elapsed = None;
        self.push_log(format!("$ 开始执行{}……", self.task_name));
        self.notify_dialogs(cx);
        cx.notify();

        let g = self.game_path.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            run_localize_task(g, sc, flag, move |ev| {
                let _ = tx.send_blocking(UiEvent::Task(ev));
            });
        });
    }

    fn start_restore(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.cancellable = false;
        self.task_name = "还原英文".to_string();
        self.cancel_flag = None;
        self.logs.clear();
        self.task_started = Some(Instant::now());
        self.task_elapsed = None;
        self.push_log("$ 开始还原英文原版……");
        self.notify_dialogs(cx);
        cx.notify();

        let g = self.game_path.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            run_restore_task(g, move |ev| {
                let _ = tx.send_blocking(UiEvent::Task(ev));
            });
        });
    }

    fn start_update_game(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.cancellable = false;
        self.task_name = "准备更新游戏".to_string();
        self.cancel_flag = None;
        self.logs.clear();
        self.task_started = Some(Instant::now());
        self.task_elapsed = None;
        self.push_log("$ 准备更新游戏……");
        self.notify_dialogs(cx);
        cx.notify();

        let g = self.game_path.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            run_update_game_task(g, move |ev| {
                let _ = tx.send_blocking(UiEvent::Task(ev));
            });
        });
    }

    fn cancel_task(&mut self, cx: &mut Context<Self>) {
        if let Some(ref flag) = self.cancel_flag {
            if self.cancellable && !flag.swap(true, Ordering::Relaxed) {
                self.cancellable = false;
                self.push_log("⚠️ 正在取消任务并清理临时文件……");
                cx.notify();
            }
        }
    }

    fn run_preflight(&self) {
        let g = self.game_path.clone();
        let st = self.info.state.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let st_eff = if valid_game(&g) && (st.is_empty() || st == "?") {
                read_state(&g).0
            } else {
                st
            };
            let pf = preflight_checks(&g, &st_eff);
            let _ = tx.send_blocking(UiEvent::LogLines(pf.lines));
        });
    }

    fn run_verify_backup(&self) {
        let g = self.game_path.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let bi = verify_backup(&g);
            let _ = tx.send_blocking(UiEvent::LogLines(bi.lines));
        });
    }

    fn run_diagnose(&self) {
        let g = self.game_path.clone();
        let st = self.info.state.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || match diagnose_logs(&g, &st) {
            Ok(lines) => {
                let _ = tx.send_blocking(UiEvent::LogLines(lines));
            }
            Err(e) => {
                let _ = tx.send_blocking(UiEvent::LogLine(format!("❌ {}", e)));
            }
        });
    }

    fn run_ini_action<F>(&self, f: F)
    where
        F: FnOnce(&std::path::Path) -> Result<String, String> + Send + 'static,
    {
        let g = self.game_path.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let msg = match f(&g) {
                Ok(m) => m,
                Err(e) => format!("❌ {}", e),
            };
            let ini = get_game_ini(&g);
            let _ = tx.send_blocking(UiEvent::IniUpdated(ini, msg));
        });
    }

    fn choose_game_dir(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择流放之路2 游戏目录".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(p) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                if !valid_game(&p) {
                    app.push_log("❌ 所选目录不是有效的官网版（Content.ggpk）或 Steam 版（Bundles2/_.index.bin）游戏目录");
                    cx.notify();
                    return;
                }
                save_game_path(&p);
                app.game_path = p;
                app.spawn_refresh(false);
                cx.notify();
            });
        })
        .detach();
    }

    fn import_filter_file(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("导入 PoE 2 物品过滤器 (.filter)".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(p) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                let is_filter = p
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("filter"));
                if !is_filter {
                    app.push_log("❌ 请选择 .filter 后缀的过滤器文件");
                    cx.notify();
                    return;
                }
                app.filter_busy = true;
                app.push_log(format!(
                    "$ 正在导入 {}……",
                    p.file_name().and_then(|s| s.to_str()).unwrap_or("")
                ));
                let g = app.game_path.clone();
                let tx = app.tx.clone();
                std::thread::spawn(move || {
                    let msg = import_filter_from_path(&g, &p);
                    let filters = list_filters(&g).unwrap_or_default();
                    let _ = tx.send_blocking(UiEvent::FilterOpDone {
                        msg,
                        filters,
                        ns_ver: None,
                    });
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn launch(&self) {
        let g = self.game_path.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let msg = match launch_game(&g) {
                Ok(m) => format!("› {}", m),
                Err(e) => format!("❌ {}", e),
            };
            let _ = tx.send_blocking(UiEvent::LogLine(msg));
        });
    }

    fn save_opts(&self) {
        let mut cfg = load_app_config();
        cfg.opts = self.opts.clone();
        let _ = save_app_config(&cfg);
    }

    fn copy_logs(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.logs.join("\n")));
        self.copy_feedback_until = Some(Instant::now() + Duration::from_secs(1));
        cx.notify();
        let tx = self.tx.clone();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = tx.send_blocking(UiEvent::CopyExpired);
        })
        .detach();
    }

    fn open_log_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let body = self.log_dialog_view.clone();
        body.update(cx, |v, _| v.scroll_handle.scroll_to_bottom());
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title("poe2zh — 完整终端输出")
                .width(px(680.0))
                .centered()
                .entrance(DialogEntrance::Fade)
                .overlay_closable(true)
                .child(body.clone())
                .footer(
                    DialogFooter::new().child(
                        Button::new("close-log-dlg")
                            .primary()
                            .h(px(32.0))
                            .px(px(14.0))
                            .rounded(px(8.0))
                            .label("关闭")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
        });
    }

    fn open_help_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.open_dialog(cx, |dialog, _, _| {
            let items = [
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
                    "GUI（GPUI + gpui-component）、Oodle 解压、OpenCC 繁转简、补丁生成与校验、过滤器翻译全部由 Rust 原生编译完成。",
                ),
            ];
            dialog
                .title("使用说明")
                .width(px(520.0))
                .centered()
                .overlay_closable(true)
                .child(
                    v_flex().gap_3().children(items.into_iter().map(|(t, b)| {
                        v_flex()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(hex(TEXT_PRIMARY_HEX))
                                    .child(t),
                            )
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .line_height(relative(1.6))
                                    .text_color(hex(TEXT_SECONDARY_HEX))
                                    .child(b),
                            )
                    })),
                )
                .footer(
                    DialogFooter::new().child(
                        Button::new("close-help-dlg")
                            .primary()
                            .h(px(32.0))
                            .px(px(14.0))
                            .rounded(px(8.0))
                            .label("知道了")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
        });
    }

    fn open_update_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_loading = true;
        self.update_err.clear();
        self.notify_dialogs(cx);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = check_update();
            let _ = tx.send_blocking(UiEvent::UpdateChecked(res));
        });

        let body = self.update_dialog_view.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title("检查更新")
                .width(px(460.0))
                .centered()
                .overlay_closable(true)
                .child(body.clone())
                .footer(
                    DialogFooter::new().child(
                        Button::new("close-upd-dlg")
                            .outline()
                            .h(px(32.0))
                            .px(px(14.0))
                            .rounded(px(8.0))
                            .label("关闭")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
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
                self.pending_scroll_zone = Some(zid);
            }
        }
    }

    // ── Header TitleBar ──

    fn render_title_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_idx = match self.tab {
            NavTab::Dashboard => 0,
            NavTab::Filters => 1,
            NavTab::Campaign => 2,
            NavTab::Compat => 3,
        };

        TitleBar::new().h(px(48.0)).pr_3().child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(hex(TEXT_PRIMARY_HEX))
                                .child("流放之路 2 汉化助手"),
                        )
                        .child(
                            Tag::custom(hex(BG_CARD), hex(TEXT_MUTED_HEX), hex(BORDER_HEX))
                                .small()
                                .rounded_full()
                                .child(format!("v{}", APP_VERSION)),
                        ),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            TabBar::new("main-nav-tabs")
                                .pill()
                                .selected_index(active_idx)
                                .on_click(cx.listener(|this, idx: &usize, _, cx| {
                                    this.tab = match *idx {
                                        1 => NavTab::Filters,
                                        2 => NavTab::Campaign,
                                        3 => NavTab::Compat,
                                        _ => NavTab::Dashboard,
                                    };
                                    cx.notify();
                                }))
                                .child(UiTab::new().label("控制台"))
                                .child(UiTab::new().label("过滤器"))
                                .child(UiTab::new().label("剧情"))
                                .child(UiTab::new().label("兼容")),
                        )
                        .child(
                            Button::new("quick-menu-btn")
                                .h(px(32.0))
                                .px_3()
                                .rounded(px(8.0))
                                .outline()
                                .label("常用")
                                .dropdown_caret(true)
                                .dropdown_menu_with_anchor(Anchor::TopRight, |menu, _, _| {
                                    menu.min_w(px(176.0))
                                        .menu_element_with_icon(
                                            Icon::new(IconName::ExternalLink),
                                            Box::new(OpenTrade),
                                            |_, _| quick_menu_row("官方市集"),
                                        )
                                        .menu_element_with_icon(
                                            Icon::new(IconName::ExternalLink),
                                            Box::new(OpenPoe2Db),
                                            |_, _| quick_menu_row("PoE2DB 资料库"),
                                        )
                                        .menu_element_with_icon(
                                            Icon::new(IconName::ExternalLink),
                                            Box::new(OpenFilterBlade),
                                            |_, _| quick_menu_row("FilterBlade"),
                                        )
                                        .menu_element_with_icon(
                                            Icon::new(IconName::ExternalLink),
                                            Box::new(OpenMaxroll),
                                            |_, _| quick_menu_row("Maxroll 攻略"),
                                        )
                                        .separator()
                                        .menu_element_with_icon(
                                            Icon::new(IconName::FolderOpen),
                                            Box::new(OpenPrefs),
                                            |_, _| quick_menu_row("Preferences 目录"),
                                        )
                                }),
                        )
                        .child(
                            Button::new("hdr-refresh-btn")
                                .size(px(32.0))
                                .rounded(px(8.0))
                                .outline()
                                .icon(Icon::new(IconName::RefreshCw).small())
                                .tooltip("重新检查")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.spawn_refresh(true);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("hdr-update-btn")
                                .size(px(32.0))
                                .rounded(px(8.0))
                                .outline()
                                .icon(Icon::new(gpui_kit::assets::IconName::Download).small())
                                .tooltip("检查更新")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_update_dialog(window, cx);
                                })),
                        )
                        .child(
                            Button::new("hdr-help-btn")
                                .size(px(32.0))
                                .rounded(px(8.0))
                                .outline()
                                .icon(
                                    Icon::new(gpui_kit::assets::IconName::CircleQuestionMark)
                                        .small(),
                                )
                                .tooltip("使用说明")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_help_dialog(window, cx);
                                })),
                        ),
                ),
        )
    }

    // ── Terminal Bar ──

    fn render_terminal_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let copied = self
            .copy_feedback_until
            .map(|t| Instant::now() < t)
            .unwrap_or(false);
        let start = self.logs.len().saturating_sub(40);
        let recent_logs: Vec<String> = self.logs[start..].to_vec();

        card_box(cx)
            .flex_shrink_0()
            .px_3()
            .py(px(9.0))
            .gap(px(6.0))
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Icon::new(gpui_kit::assets::IconName::Terminal)
                                    .small()
                                    .text_color(hex(BLUE_HEX)),
                            )
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .text_color(hex(TEXT_PRIMARY_HEX))
                                    .child("poe2zh — 终端输出"),
                            )
                            .when(self.busy, |el| {
                                el.child(Spinner::new().small()).child(
                                    div()
                                        .text_size(px(13.0))
                                        .text_color(hex(BLUE_HEX))
                                        .child(format!("进行中：{}", self.task_name)),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                Button::new("term-diag-btn")
                                    .size(px(28.0))
                                    .rounded(px(7.0))
                                    .outline()
                                    .icon(Icon::new(gpui_kit::assets::IconName::Activity).small())
                                    .tooltip("日志体检（只读）")
                                    .on_click(cx.listener(|this, _, _, _| this.run_diagnose())),
                            )
                            .when(self.busy && self.cancellable, |el| {
                                el.child(
                                    Button::new("term-cancel-btn")
                                        .size(px(28.0))
                                        .rounded(px(7.0))
                                        .danger()
                                        .icon(Icon::new(IconName::Close).small())
                                        .tooltip("取消当前任务")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.cancel_task(cx)),
                                        ),
                                )
                            })
                            .child(
                                Button::new("term-copy-btn")
                                    .size(px(28.0))
                                    .rounded(px(7.0))
                                    .outline()
                                    .icon(Icon::new(IconName::Copy).small())
                                    .tooltip(if copied { "已复制" } else { "复制日志" })
                                    .on_click(cx.listener(|this, _, _, cx| this.copy_logs(cx))),
                            )
                            .child(
                                Button::new("term-expand-btn")
                                    .size(px(28.0))
                                    .rounded(px(7.0))
                                    .outline()
                                    .icon(Icon::new(gpui_kit::assets::IconName::Maximize2).small())
                                    .tooltip("展开完整终端")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_log_dialog(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .h(px(69.0))
                    .w_full()
                    .bg(hex(BG_SOFT))
                    .border_1()
                    .border_color(hex(BORDER_HEX))
                    .rounded(px(7.0))
                    .overflow_hidden()
                    .child(scroll_box(
                        "top-term-scroll",
                        &self.term_scroll,
                        v_flex()
                            .px(px(10.0))
                            .py(px(6.0))
                            .gap(px(2.0))
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(12.0))
                            .line_height(relative(1.6))
                            .children(recent_logs.into_iter().map(|line| {
                                let col = log_color(&line);
                                div().text_color(col).child(line)
                            })),
                    )),
            )
    }

    fn render_watch_banner(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if !self.watch.needs_repatch {
            return div().into_any_element();
        }
        let sc = self.watch.last_lang != "zh";
        h_flex()
            .flex_shrink_0()
            .justify_between()
            .items_center()
            .bg(hex(AMBER_BG_HEX))
            .border_1()
            .border_color(hex(AMBER_BORDER_HEX))
            .rounded(px(10.0))
            .px_3()
            .py_2()
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(hex(AMBER_HEX))
                    .child(self.watch.msg.clone()),
            )
            .child(
                Button::new("watch-repatch-btn")
                    .h(px(32.0))
                    .px_3()
                    .rounded(px(7.0))
                    .primary()
                    .disabled(self.busy)
                    .label("一键重新汉化")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.target_sc = sc;
                        this.start_localize(sc, cx);
                    })),
            )
            .into_any_element()
    }

    // ── Tab 1: Dashboard ──

    fn render_dashboard(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let can_act = self.info.valid && !self.busy && !self.info.running;
        let can_restore = can_act && self.info.has_official && is_localized(&self.info.state);
        let can_ini = self.info.valid && self.ini.exists && !self.info.running;
        let can_fullmap = self.info.valid && !self.info.running && !self.busy && !self.fullmap_busy;
        let can_marker = self.info.valid && !self.info.running && !self.busy && !self.marker_busy;

        let (dot_col, state_title) = match self.info.state.as_str() {
            "ZHS" => (hex(GREEN_HEX), "简体中文"),
            "ZH" => (hex(BLUE_HEX), "繁体中文"),
            "EN" => (hex(TEXT_MUTED_HEX), "英文原版"),
            _ => {
                if !self.info.valid {
                    (hex(RED_HEX), "未找到游戏")
                } else {
                    (hex(AMBER_HEX), "未识别")
                }
            }
        };

        let ver_line = if self.info.valid {
            if !self.game_ver.local.is_empty() {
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
            }
        } else {
            "请选择 Steam 版或官网独立版《流放之路 2》目录。".to_string()
        };

        let mut dates = Vec::new();
        if !self.game_ver.local_date.is_empty() {
            dates.push(format!("本机更新 {}", self.game_ver.local_date));
        }
        if !self.game_ver.server_date.is_empty() {
            dates.push(format!("官方发布 {}", self.game_ver.server_date));
        }
        let date_line = dates.join(" · ");

        let loc_label = if self.target_sc {
            "一键汉化（简中）"
        } else {
            "一键汉化（繁中）"
        };
        let launch_label = match self.info.state.as_str() {
            "ZHS" => "进入游戏（简体中文）",
            "ZH" => "进入游戏（繁体中文）",
            _ => "进入游戏",
        };
        let qf_idx = match self.opts.quest_font.as_str() {
            "std" => 0,
            "large" => 1,
            _ => 2,
        };

        // INI preset summary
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

        let is_m4 = self.ini.width == "1920" && self.ini.screenspace == "0";
        let is_2k = self.ini.width == "2560";

        let active_preset = ButtonCustomVariant::new(cx)
            .color(hex(BLUE_HEX))
            .foreground(hex(BLUE_HEX))
            .hover(hex(0xbfdbfe))
            .active(hex(0x93c5fd));

        // Left Column
        let left_col = v_flex()
            .flex_1()
            .w_full()
            .min_w_0()
            .gap(px(12.0))
            // 1. Status card
            .child(
                card_box(cx)
                    .gap(px(6.0))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(div().size(px(10.0)).rounded_full().bg(dot_col))
                                    .child(
                                        div()
                                            .text_size(px(20.0))
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .text_color(hex(TEXT_PRIMARY_HEX))
                                            .child(state_title),
                                    )
                                    .when(self.info.valid, |el| {
                                        let steam = self.info.mode == "steam";
                                        el.child(
                                            Tag::custom(
                                                hex(if steam { STEAM_BG_HEX } else { BG_SOFT }),
                                                hex(if steam {
                                                    STEAM_TEXT_HEX
                                                } else {
                                                    TEXT_SECONDARY_HEX
                                                }),
                                                hex(if steam {
                                                    STEAM_BORDER_HEX
                                                } else {
                                                    BORDER_HEX
                                                }),
                                            )
                                            .small()
                                            .child(if steam { "Steam 版" } else { "官网版" }),
                                        )
                                    })
                                    .when(self.info.running, |el| {
                                        el.child(
                                            Tag::custom(
                                                hex(GREEN_BG_HEX),
                                                hex(GREEN_TEXT_HEX),
                                                hex(GREEN_BORDER_HEX),
                                            )
                                            .small()
                                            .child("运行中"),
                                        )
                                    }),
                            )
                            .child(
                                TabBar::new("target-lang-seg")
                                    .segmented()
                                    .selected_index(if self.target_sc { 1 } else { 0 })
                                    .on_click(cx.listener(|this, idx: &usize, _, cx| {
                                        this.target_sc = *idx == 1;
                                        cx.notify();
                                    }))
                                    .child(UiTab::new().label("繁中"))
                                    .child(UiTab::new().label("简中")),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(if self.game_ver.newer || self.game_ver.steam_pending {
                                hex(AMBER_HEX)
                            } else {
                                hex(TEXT_MUTED_HEX)
                            })
                            .child(ver_line),
                    )
                    .when(!date_line.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(hex(TEXT_MUTED_HEX))
                                .child(date_line),
                        )
                    })
                    .when(!self.info.state_err.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(hex(RED_HEX))
                                .child(self.info.state_err.clone()),
                        )
                    })
                    .when(self.info.valid && self.game_ver.steam_pending, |el| {
                        el.child(
                            div().pt_1().child(
                                Button::new("steam-upd-btn")
                                    .h(px(32.0))
                                    .px_3()
                                    .rounded(px(7.0))
                                    .outline()
                                    .disabled(self.busy)
                                    .label("还原并打开 Steam 更新")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.start_update_game(cx)),
                                    ),
                            ),
                        )
                    })
                    .child(group_break())
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(14.0))
                                            .text_color(hex(TEXT_MUTED_HEX))
                                            .child("游戏目录"),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_ellipsis()
                                            .text_size(px(13.0))
                                            .text_color(hex(TEXT_SECONDARY_HEX))
                                            .child(self.info.path.clone()),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .flex_shrink_0()
                                    .child(
                                        Button::new("choose-dir-btn")
                                            .h(px(32.0))
                                            .px(px(12.0))
                                            .rounded(px(7.0))
                                            .outline()
                                            .disabled(self.busy)
                                            .label("更改")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.choose_game_dir(cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("open-dir-btn")
                                            .h(px(32.0))
                                            .px(px(12.0))
                                            .rounded(px(7.0))
                                            .outline()
                                            .disabled(!self.info.valid)
                                            .label("打开")
                                            .on_click(cx.listener(|this, _, _, _| {
                                                open_folder(&this.game_path);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .text_color(hex(TEXT_MUTED_HEX))
                                            .child("原版备份"),
                                    )
                                    .child(if self.info.has_official {
                                        Tag::custom(
                                            hex(GREEN_BG_HEX),
                                            hex(GREEN_TEXT_HEX),
                                            hex(GREEN_BORDER_HEX),
                                        )
                                        .small()
                                        .child("已备份")
                                    } else {
                                        Tag::custom(
                                            hex(BG_SOFT),
                                            hex(TEXT_MUTED_HEX),
                                            hex(BORDER_HEX),
                                        )
                                        .small()
                                        .child("未备份")
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .flex_shrink_0()
                                    .child(
                                        Button::new("preflight-btn")
                                            .h(px(32.0))
                                            .px(px(12.0))
                                            .rounded(px(7.0))
                                            .outline()
                                            .disabled(!self.info.valid || self.busy)
                                            .label("预检")
                                            .on_click(
                                                cx.listener(|this, _, _, _| this.run_preflight()),
                                            ),
                                    )
                                    .child(
                                        Button::new("verify-bak-btn")
                                            .h(px(32.0))
                                            .px(px(12.0))
                                            .rounded(px(7.0))
                                            .outline()
                                            .disabled(!self.info.valid || self.busy)
                                            .label("校验备份")
                                            .on_click(cx.listener(|this, _, _, _| {
                                                this.run_verify_backup()
                                            })),
                                    )
                                    .child(
                                        Button::new("open-bak-btn")
                                            .h(px(32.0))
                                            .px(px(12.0))
                                            .rounded(px(7.0))
                                            .outline()
                                            .disabled(!self.info.has_official)
                                            .label("打开")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Err(e) = open_backup(&this.game_path) {
                                                    this.push_log(format!("❌ {}", e));
                                                    cx.notify();
                                                }
                                            })),
                                    ),
                            ),
                    ),
            )
            // 2. Primary action buttons
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("localize-btn")
                            .primary()
                            .flex_1()
                            .h(px(42.0))
                            .rounded(px(9.0))
                            .text_size(px(14.0))
                            .disabled(!can_act)
                            .label(loc_label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let sc = this.target_sc;
                                this.start_localize(sc, cx);
                            })),
                    )
                    .child(
                        Button::new("restore-btn")
                            .outline()
                            .flex_1()
                            .h(px(42.0))
                            .rounded(px(9.0))
                            .text_size(px(14.0))
                            .disabled(!can_restore)
                            .label("还原英文")
                            .on_click(cx.listener(|this, _, _, cx| this.start_restore(cx))),
                    ),
            )
            .child(
                Button::new("launch-btn")
                    .outline()
                    .w_full()
                    .h(px(40.0))
                    .rounded(px(9.0))
                    .text_size(px(14.0))
                    .disabled(!can_act)
                    .label(launch_label)
                    .on_click(cx.listener(|this, _, _, _| this.launch())),
            )
            // 3. Patch Options Card
            .child(
                card_box(cx)
                    .flex_1()
                    .gap(px(7.0))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(section_title("简中补丁选项"))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(hex(TEXT_MUTED_HEX))
                                    .child("选完点「一键汉化」生效"),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(switch_tile(
                                "opt-bold",
                                "加粗字体",
                                "",
                                self.opts.font_bold,
                                true,
                                cx.listener(|this, checked: &bool, _, cx| {
                                    this.opts.font_bold = *checked;
                                    this.save_opts();
                                    cx.notify();
                                }),
                            ))
                            .child(switch_tile(
                                "opt-mainq",
                                "主线 ★★ 标注",
                                "",
                                self.opts.mark_main_quests,
                                true,
                                cx.listener(|this, checked: &bool, _, cx| {
                                    this.opts.mark_main_quests = *checked;
                                    this.save_opts();
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(
                                div().flex_1().min_w_0().child(
                                    switch_tile(
                                        "opt-glossary",
                                        "常用术语微调词典",
                                        "",
                                        self.opts.glossary,
                                        true,
                                        cx.listener(|this, checked: &bool, _, cx| {
                                            this.opts.glossary = *checked;
                                            this.save_opts();
                                            cx.notify();
                                        }),
                                    )
                                    .w_full()
                                    .flex_none(),
                                ),
                            )
                            .child(div().flex_1().min_w_0()),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .pt(px(2.0))
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .text_color(hex(TEXT_PRIMARY_HEX))
                                    .child("任务追踪字号"),
                            )
                            .child(
                                TabBar::new("quest-font-seg")
                                    .segmented()
                                    .selected_index(qf_idx)
                                    .on_click(cx.listener(|this, idx: &usize, _, cx| {
                                        this.opts.quest_font = match *idx {
                                            0 => "std",
                                            1 => "large",
                                            _ => "xl",
                                        }
                                        .to_string();
                                        this.save_opts();
                                        cx.notify();
                                    }))
                                    .child(UiTab::new().label("标准"))
                                    .child(UiTab::new().label("偏大"))
                                    .child(UiTab::new().label("大号")),
                            ),
                    ),
            );

        // Right Column
        let items_on = self.ini.eng_items;
        let skills_on = self.ini.eng_skills;
        let perf_on = self.ini.perf_compact;
        let map_on = self.ini.map_clear;
        let mini_on = self.ini.mini_life_bar;
        let life_on = self.ini.life_levels;
        let sock_on = self.ini.always_sockets;
        let aura_on = self.ini.aura_icons;
        let mute_on = self.ini.mute_bg;
        let tri_on = self.ini.triple_buf;
        let fullmap_on = self.fullmap_on;
        let marker_on = self.marker_on;

        let right_col = v_flex()
            .flex_1()
            .w_full()
            .min_w_0()
            .gap(px(12.0))
            // 1. Mac 画面预设
            .child(
                card_box(cx)
                    .gap(px(7.0))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(section_title("Mac 画面预设"))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(hex(TEXT_MUTED_HEX))
                                    .child("退出游戏切换 · 自动备份"),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .bg(hex(BG_SOFT))
                            .border_1()
                            .border_color(hex(BORDER_HEX))
                            .rounded(px(7.0))
                            .px(px(10.0))
                            .py(px(6.0))
                            .text_ellipsis()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(12.0))
                            .text_color(hex(TEXT_SECONDARY_HEX))
                            .child(status_summary),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(preset_btn(
                                "preset-m4",
                                "M4 保帧优化",
                                can_ini,
                                is_m4,
                                active_preset,
                                cx.listener(|this, _, _, _| {
                                    this.run_ini_action(|g| apply_ini_preset(g, "m4perf"))
                                }),
                            ))
                            .child(preset_btn(
                                "preset-2k",
                                "清晰 2K",
                                can_ini,
                                is_2k,
                                active_preset,
                                cx.listener(|this, _, _, _| {
                                    this.run_ini_action(|g| apply_ini_preset(g, "sharp2k"))
                                }),
                            ))
                            .child(preset_btn(
                                "preset-bak",
                                "恢复备份",
                                can_ini && self.ini.has_backup,
                                false,
                                active_preset,
                                cx.listener(|this, _, _, _| {
                                    this.run_ini_action(|g| apply_ini_preset(g, "restore"))
                                }),
                            )),
                    ),
            )
            // 2. 双语与界面
            .child(
                card_box(cx)
                    .flex_1()
                    .gap(px(6.0))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(section_title("双语与界面"))
                            .child(
                                Button::new("ini-qol-btn")
                                    .h(px(32.0))
                                    .px(px(12.0))
                                    .rounded(px(7.0))
                                    .outline()
                                    .disabled(!can_ini)
                                    .label("一键推荐")
                                    .on_click(cx.listener(|this, _, _, _| {
                                        this.run_ini_action(|g| set_qol_enhanced(g, true));
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(switch_tile(
                                "ini-items",
                                "物品英文原名",
                                "",
                                items_on,
                                can_ini,
                                cx.listener(move |this, on: &bool, _, _| {
                                    let on = *on;
                                    this.run_ini_action(move |g| set_bilingual(g, on, skills_on));
                                }),
                            ))
                            .child(switch_tile(
                                "ini-skills",
                                "技能英文原名",
                                "",
                                skills_on,
                                can_ini,
                                cx.listener(move |this, on: &bool, _, _| {
                                    let on = *on;
                                    this.run_ini_action(move |g| set_bilingual(g, items_on, on));
                                }),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(switch_tile(
                                "ini-perf",
                                "精简 F1 面板",
                                "",
                                perf_on,
                                can_ini,
                                cx.listener(|this, on: &bool, _, _| {
                                    let on = *on;
                                    this.run_ini_action(move |g| set_perf_overlay(g, on));
                                }),
                            ))
                            .child(switch_tile(
                                "ini-mapc",
                                "高对比 Tab 地图",
                                "",
                                map_on,
                                can_ini,
                                cx.listener(|this, on: &bool, _, _| {
                                    let on = *on;
                                    this.run_ini_action(move |g| set_map_clear(g, on));
                                }),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_stretch()
                            .child(switch_tile_accent(
                                "ini-fullmap",
                                "开全图",
                                "",
                                fullmap_on,
                                can_fullmap,
                                RED_HEX,
                                cx.listener(|this, on: &bool, window, cx| {
                                    if *on {
                                        this.confirm_fullmap(window, cx);
                                    } else {
                                        this.run_fullmap(false, cx);
                                    }
                                }),
                            ))
                            .child(switch_tile(
                                "ini-mini",
                                "头顶血蓝条",
                                "",
                                mini_on,
                                can_ini,
                                cx.listener(|this, on: &bool, _, _| {
                                    let on = *on;
                                    this.run_ini_action(move |g| {
                                        set_ini_toggle(g, "miniLifeBar", on)
                                    });
                                }),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(switch_tile(
                                "ini-life",
                                "血球数值",
                                "",
                                life_on,
                                can_ini,
                                cx.listener(|this, on: &bool, _, _| {
                                    let on = *on;
                                    this.run_ini_action(move |g| {
                                        set_ini_toggle(g, "lifeLevels", on)
                                    });
                                }),
                            ))
                            .child(switch_tile(
                                "ini-sock",
                                "常驻插槽",
                                "",
                                sock_on,
                                can_ini,
                                cx.listener(|this, on: &bool, _, _| {
                                    let on = *on;
                                    this.run_ini_action(move |g| {
                                        set_ini_toggle(g, "alwaysSockets", on)
                                    });
                                }),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(switch_tile(
                                "ini-aura",
                                "光环图标",
                                "",
                                aura_on,
                                can_ini,
                                cx.listener(|this, on: &bool, _, _| {
                                    let on = *on;
                                    this.run_ini_action(move |g| set_ini_toggle(g, "auraIcons", on));
                                }),
                            ))
                            .child(switch_tile(
                                "ini-mute",
                                "切后台静音",
                                "",
                                mute_on,
                                can_ini,
                                cx.listener(|this, on: &bool, _, _| {
                                    let on = *on;
                                    this.run_ini_action(move |g| set_ini_toggle(g, "muteBg", on));
                                }),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(switch_tile(
                                "ini-marker",
                                "个人定位放大",
                                "",
                                marker_on,
                                can_marker,
                                cx.listener(|this, on: &bool, _, cx| {
                                    this.run_marker(*on, cx);
                                }),
                            ))
                            .child(switch_tile(
                                "ini-tri",
                                "三重缓冲",
                                "",
                                tri_on,
                                can_ini,
                                cx.listener(|this, on: &bool, _, _| {
                                    let on = *on;
                                    this.run_ini_action(move |g| set_ini_toggle(g, "tripleBuf", on));
                                }),
                            )),
                    )
                    .child(group_break())
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .text_color(hex(TEXT_PRIMARY_HEX))
                                            .child("Tab 地图参数"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(hex(TEXT_MUTED_HEX))
                                            .child("0–1 · 推荐 地形 0.15 / 地图 1"),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .text_color(hex(TEXT_SECONDARY_HEX))
                                            .child("地形"),
                                    )
                                    .child(
                                        div().w(px(68.0)).h(px(32.0)).child(
                                            Input::new(&self.geo_input)
                                                .h(px(32.0))
                                                .py(px(4.0))
                                                .disabled(!can_ini),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .text_color(hex(TEXT_SECONDARY_HEX))
                                            .child("地图"),
                                    )
                                    .child(
                                        div().w(px(68.0)).h(px(32.0)).child(
                                            Input::new(&self.walk_input)
                                                .h(px(32.0))
                                                .py(px(4.0))
                                                .disabled(!can_ini),
                                        ),
                                    )
                                    .child(
                                        Button::new("apply-map-btn")
                                            .h(px(32.0))
                                            .px(px(12.0))
                                            .rounded(px(7.0))
                                            .outline()
                                            .disabled(!can_ini)
                                            .label("应用")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let geo =
                                                    this.geo_input.read(cx).value().to_string();
                                                let walk =
                                                    this.walk_input.read(cx).value().to_string();
                                                this.run_ini_action(move |g| {
                                                    set_map_alpha(g, &geo, &walk)
                                                });
                                            })),
                                    ),
                            ),
                    ),
            );

        h_flex()
            .flex_1()
            .min_h_0()
            .gap(px(10.0))
            .items_stretch()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_y_scrollbar()
                    .child(left_col),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_y_scrollbar()
                    .child(right_col),
            )
    }

    // ── Tab 2: Filters ──

    fn render_compat(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .gap(px(9.0))
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(section_title("闪退兼容"))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(hex(TEXT_MUTED_HEX))
                            .child("选完点「一键汉化」生效"),
                    ),
            )
            .child(
                card_box(cx).gap(px(8.0)).child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .gap_3()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .text_size(px(14.0))
                                        .text_color(hex(TEXT_PRIMARY_HEX))
                                        .child("墓志铭佣兵流放者"),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(hex(TEXT_MUTED_HEX))
                                        .line_height(relative(1.45))
                                        .child("Mac 客户端没有 Mercenary 职业。进入「墓志铭」会加载 ExileMercenary，然后直接退出。打开后，汉化时把这两只流放者改成已有的 Sorceress。"),
                                ),
                        )
                        .child(
                            Switch::new("compat-mercenary")
                                .small()
                                .checked(self.opts.crash_compat)
                                .color(hex(BLUE_HEX))
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.opts.crash_compat = *checked;
                                    this.save_opts();
                                    cx.notify();
                                })),
                        ),
                ),
            )
    }

    fn render_filters(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let valid = self.info.valid;
        let tier_idx = self
            .ns_select
            .read(cx)
            .selected_index(cx)
            .map(|p| p.row)
            .unwrap_or(self.ns_tier_idx);
        self.ns_tier_idx = tier_idx.min(NS_TIERS.len().saturating_sub(1));

        let ns_status = if !self.ns_ver.local_tag.is_empty() {
            if self.ns_ver.has_update {
                Some((
                    format!(
                        "有新版 {} → {}（{}）",
                        self.ns_ver.local_tag, self.ns_ver.remote_tag, self.ns_ver.remote_date
                    ),
                    hex(AMBER_HEX),
                ))
            } else {
                Some((
                    format!(
                        "已是最新 {}（{}）",
                        self.ns_ver.local_tag, self.ns_ver.local_date
                    ),
                    hex(GREEN_TEXT_HEX),
                ))
            }
        } else if !self.ns_ver.remote_tag.is_empty() {
            Some((
                format!(
                    "最新 Release：{}（{}）",
                    self.ns_ver.remote_tag, self.ns_ver.remote_date
                ),
                hex(AMBER_HEX),
            ))
        } else {
            None
        };

        let items = self.filters.clone();

        v_flex()
            .flex_1()
            .min_h_0()
            .gap(px(8.0))
            .child(
                card_box(cx)
                    .flex_shrink_0()
                    .gap(px(6.0))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(section_title("NeverSink 官方过滤器"))
                            .when_some(ns_status, |el, (msg, col)| {
                                el.child(div().text_size(px(13.0)).text_color(col).child(msg))
                            }),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div().w(px(292.0)).h(px(36.0)).child(
                                            Select::new(&self.ns_select)
                                                .h(px(36.0))
                                                .py(px(6.0))
                                                .px_3()
                                                .focus_ring(false)
                                                .menu_max_h(px(250.0)),
                                        ),
                                    )
                                    .child(
                                        Button::new("ns-dl-btn")
                                            .h(px(36.0))
                                            .px(px(14.0))
                                            .rounded(px(8.0))
                                            .primary()
                                            .disabled(!valid || self.filter_busy)
                                            .label(if self.filter_busy {
                                                "处理中…"
                                            } else {
                                                "下载并安装"
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let tier = NS_TIERS[this.ns_tier_idx].0.to_string();
                                                this.filter_busy = true;
                                                this.push_log(format!(
                                                    "$ 正在下载 NeverSink {} 并适配语言……",
                                                    tier
                                                ));
                                                let g = this.game_path.clone();
                                                let tx = this.tx.clone();
                                                std::thread::spawn(move || {
                                                    let msg = download_neversink(&g, &tier);
                                                    let filters =
                                                        list_filters(&g).unwrap_or_default();
                                                    let ns = neversink_version();
                                                    let _ = tx.send_blocking(UiEvent::FilterOpDone {
                                                        msg,
                                                        filters,
                                                        ns_ver: Some(ns),
                                                    });
                                                });
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("import-filter-btn")
                                            .h(px(36.0))
                                            .px(px(14.0))
                                            .rounded(px(8.0))
                                            .outline()
                                            .disabled(!valid || self.filter_busy)
                                            .label("导入本地 .filter")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.import_filter_file(cx);
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("filter-refresh-btn")
                                            .h(px(36.0))
                                            .px(px(14.0))
                                            .rounded(px(8.0))
                                            .outline()
                                            .disabled(!valid)
                                            .label("刷新")
                                            .on_click(cx.listener(|this, _, _, _| {
                                                let g = this.game_path.clone();
                                                let tx = this.tx.clone();
                                                std::thread::spawn(move || {
                                                    let list =
                                                        list_filters(&g).unwrap_or_default();
                                                    let _ =
                                                        tx.send_blocking(UiEvent::FiltersLoaded(list));
                                                });
                                            })),
                                    )
                                    .child(
                                        Button::new("filter-open-btn")
                                            .h(px(36.0))
                                            .px(px(14.0))
                                            .rounded(px(8.0))
                                            .outline()
                                            .disabled(!valid)
                                            .label("打开目录")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Err(e) = open_filters_dir(&this.game_path) {
                                                    this.push_log(format!("❌ {}", e));
                                                    cx.notify();
                                                }
                                            })),
                                    ),
                            ),
                    ),
            )
            .child(
                card_box(cx)
                    .flex_1()
                    .min_h_0()
                    .gap(px(6.0))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(section_title(format!("已安装过滤器（{}）", items.len())))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(hex(TEXT_MUTED_HEX))
                                    .child("进游戏 Esc → 选项 → 界面 → 物品过滤器 选择"),
                            ),
                    )
                    .child(
                        div()
                            .id("filters-list-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .map(|el| {
                                if items.is_empty() {
                                    el.child(
                                        div()
                                            .py_8()
                                            .text_center()
                                            .text_size(px(14.0))
                                            .text_color(hex(TEXT_MUTED_HEX))
                                            .child("暂无已安装过滤器，可在上方一键下载 NeverSink 或导入本地 .filter 文件。"),
                                    )
                                } else {
                                    el.child(v_flex().gap(px(6.0)).children(items.into_iter().enumerate().map(
                                        |(ix, item)| {
                                            let name_tr = item.name.clone();
                                            let name_del = item.name.clone();
                                            h_flex()
                                                .justify_between()
                                                .items_center()
                                                .bg(hex(BG_SOFT))
                                                .border_1()
                                                .border_color(hex(BORDER_HEX))
                                                .rounded(px(8.0))
                                                .px_3()
                                                .py_2()
                                                .child(
                                                    v_flex()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(14.0))
                                                                .text_color(hex(TEXT_PRIMARY_HEX))
                                                                .child(item.name.clone()),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(12.0))
                                                                .text_color(hex(TEXT_MUTED_HEX))
                                                                .child(format!(
                                                                    "{:.1} KB · {}",
                                                                    item.size as f64 / 1024.0,
                                                                    item.mod_time
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    h_flex()
                                                        .gap_2()
                                                        .child(
                                                            Button::new(("flt-tr", ix))
                                                                .h(px(32.0))
                                                                .px(px(12.0))
                                                                .rounded(px(7.0))
                                                                .outline()
                                                                .disabled(
                                                                    !valid || self.filter_busy,
                                                                )
                                                                .label("转中文")
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        let name = name_tr.clone();
                                                                        this.filter_busy = true;
                                                                        this.push_log(format!(
                                                                            "$ 正在适配过滤器语言：{}……",
                                                                            name
                                                                        ));
                                                                        let g =
                                                                            this.game_path.clone();
                                                                        let tx = this.tx.clone();
                                                                        std::thread::spawn(move || {
                                                                            let msg =
                                                                                translate_filter(
                                                                                    &g, &name,
                                                                                );
                                                                            let filters =
                                                                                list_filters(&g)
                                                                                    .unwrap_or_default(
                                                                                    );
                                                                            let _ = tx.send_blocking(
                                                                                UiEvent::FilterOpDone {
                                                                                    msg,
                                                                                    filters,
                                                                                    ns_ver: None,
                                                                                },
                                                                            );
                                                                        });
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                        )
                                                        .child(
                                                            Button::new(("flt-del", ix))
                                                                .h(px(32.0))
                                                                .px(px(12.0))
                                                                .rounded(px(7.0))
                                                                .outline()
                                                                .disabled(
                                                                    !valid || self.filter_busy,
                                                                )
                                                                .label("删除")
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        let g =
                                                                            this.game_path.clone();
                                                                        match delete_filter(
                                                                            &g, &name_del,
                                                                        ) {
                                                                            Ok(()) => {
                                                                                this.push_log(format!(
                                                                                    "✅ 已删除过滤器：{}",
                                                                                    name_del
                                                                                ));
                                                                                this.filters =
                                                                                    list_filters(&g)
                                                                                        .unwrap_or_default(
                                                                                        );
                                                                            }
                                                                            Err(e) => {
                                                                                this.push_log(
                                                                                    format!(
                                                                                        "❌ {}",
                                                                                        e
                                                                                    ),
                                                                                );
                                                                            }
                                                                        }
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                        ),
                                                )
                                        },
                                    )))
                                }
                            }),
                    ),
            )
    }

    // ── Tab 3: Campaign ──

    fn step_is_main(step: &crate::campaign::StepData) -> bool {
        !step.opt && !step.text.starts_with("（可选）")
    }


    fn render_campaign(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let act_opt = self
            .campaign
            .acts
            .iter()
            .find(|a| a.act == self.selected_act)
            .cloned();
        let act_range = act_opt
            .as_ref()
            .map(|a| a.range.clone())
            .unwrap_or_default();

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

        let pending_scroll = self.pending_scroll_zone.take();
        let mut visible_zones = Vec::new();
        let mut scroll_target_ix = None;
        if let Some(ref act) = act_opt {
            for z in &act.zones {
                let steps: Vec<_> = z
                    .steps
                    .iter()
                    .filter(|s| {
                        (!self.only_perm || s.tags.iter().any(|t| t.k == "perm"))
                            && (!self.only_main || Self::step_is_main(s))
                    })
                    .cloned()
                    .collect();
                if (self.only_perm || self.only_main) && steps.is_empty() {
                    continue;
                }
                if pending_scroll.as_deref() == Some(z.id.as_str()) {
                    scroll_target_ix = Some(visible_zones.len());
                }
                visible_zones.push((z.clone(), steps));
            }
        }
        if let Some(ix) = scroll_target_ix {
            self.campaign_scroll.scroll_to_top_of_item(ix);
        }

        v_flex()
            .flex_1()
            .min_h_0()
            .gap(px(8.0))
            .child(
                card_box(cx)
                    .flex_shrink_0()
                    .gap(px(6.0))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(section_title("剧情助手"))
                                    .child(
                                        h_flex()
                                            .gap(px(2.0))
                                            .p(px(3.0))
                                            .bg(hex(BG_TINT))
                                            .rounded_full()
                                            .children((1..=6u32).map(|n| {
                                                let on = self.selected_act == n;
                                                div()
                                                    .id(SharedString::from(format!("camp-act-{n}")))
                                                    .px(px(10.0))
                                                    .py(px(4.0))
                                                    .rounded_full()
                                                    .text_size(px(13.0))
                                                    .cursor_pointer()
                                                    .when(on, |d| {
                                                        d.bg(hex(BLUE_SOFT_HEX))
                                                            .text_color(hex(BLUE_HEX))
                                                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                                                    })
                                                    .when(!on, |d| {
                                                        d.text_color(hex(TEXT_SECONDARY_HEX))
                                                    })
                                                    .child(format!("第{n}幕"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.selected_act = n;
                                                        this.campaign_scroll
                                                            .scroll_to_top_of_item(0);
                                                        cx.notify();
                                                    }))
                                            })),
                                    )
                                    .when(!act_range.is_empty(), |el| {
                                        el.child(
                                            Tag::custom(
                                                hex(BG_SOFT),
                                                hex(TEXT_MUTED_HEX),
                                                hex(BORDER_HEX),
                                            )
                                            .small()
                                            .child(act_range),
                                        )
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap_3()
                                    .items_center()
                                    .child(
                                        Checkbox::new("camp-only-main")
                                            .label("仅显示主线")
                                            .checked(self.only_main)
                                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                                this.only_main = *on;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Checkbox::new("camp-only-perm")
                                            .label("仅永久奖励")
                                            .checked(self.only_perm)
                                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                                this.only_perm = *on;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Checkbox::new("camp-follow-zone")
                                            .label("跟随区域")
                                            .checked(self.follow_zone)
                                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                                this.follow_zone = *on;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("camp-reset-btn")
                                            .h(px(32.0))
                                            .px(px(12.0))
                                            .rounded(px(7.0))
                                            .outline()
                                            .label("重置本幕")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(act) = this
                                                    .campaign
                                                    .acts
                                                    .iter()
                                                    .find(|a| a.act == this.selected_act)
                                                {
                                                    for z in &act.zones {
                                                        for s in &z.steps {
                                                            this.done_steps.remove(&s.id);
                                                        }
                                                    }
                                                    save_campaign_done(&this.done_steps);
                                                    cx.notify();
                                                }
                                            })),
                                    ),
                            ),
                    )
                    .child(group_break())
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(hex(TEXT_SECONDARY_HEX))
                                    .child(zone_desc),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("camp-refresh-zone")
                                            .h(px(32.0))
                                            .px(px(12.0))
                                            .rounded(px(7.0))
                                            .outline()
                                            .disabled(!self.info.valid)
                                            .label("刷新区域")
                                            .on_click(cx.listener(|this, _, _, _| {
                                                let g = this.game_path.clone();
                                                let tx = this.tx.clone();
                                                std::thread::spawn(move || {
                                                    let z = get_current_zone(&g);
                                                    let _ =
                                                        tx.send_blocking(UiEvent::ZoneLoaded(z));
                                                });
                                            })),
                                    )
                                    .child(
                                        Button::new("camp-locate-zone")
                                            .h(px(32.0))
                                            .px(px(12.0))
                                            .rounded(px(7.0))
                                            .outline()
                                            .disabled(!self.zone.found)
                                            .label("定位当前")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.sync_zone_to_act(true);
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    ),
            )
            .child(
                div().flex_1().min_h_0().child(scroll_box(
                    "campaign-zones-scroll",
                    &self.campaign_scroll,
                    v_flex()
                        .gap(px(8.0))
                        .children(visible_zones.into_iter().map(|(z, steps)| {
                            let is_current = (!self.zone.area_id.is_empty()
                                && z.id == self.zone.area_id)
                                || (!self.zone.name.is_empty() && z.zh == self.zone.name);

                            v_flex()
                                .bg(hex(if is_current { BG_TINT } else { BG_CARD }))
                                .border_1()
                                .border_color(hex(if is_current { BLUE_HEX } else { BORDER_HEX }))
                                .rounded(px(10.0))
                                .px_3()
                                .py(px(10.0))
                                .gap(px(6.0))
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(px(15.0))
                                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                                .text_color(hex(if is_current {
                                                    BLUE_HEX
                                                } else {
                                                    TEXT_PRIMARY_HEX
                                                }))
                                                .child(z.zh.clone()),
                                        )
                                        .when(!z.lvl.is_empty(), |el| {
                                            el.child(
                                                Tag::custom(
                                                    hex(BG_SOFT),
                                                    hex(TEXT_MUTED_HEX),
                                                    hex(BORDER_HEX),
                                                )
                                                .small()
                                                .child(format!("Lv.{}", z.lvl)),
                                            )
                                        })
                                        .when(z.town, |el| {
                                            el.child(
                                                Tag::custom(
                                                    hex(GREEN_BG_HEX),
                                                    hex(GREEN_TEXT_HEX),
                                                    hex(GREEN_BORDER_HEX),
                                                )
                                                .small()
                                                .child("城镇"),
                                            )
                                        })
                                        .when(z.wp, |el| {
                                            el.child(
                                                Tag::custom(
                                                    hex(BLUE_SOFT_HEX),
                                                    hex(BLUE_HEX),
                                                    hex(BORDER_HEX),
                                                )
                                                .small()
                                                .child("传送点"),
                                            )
                                        })
                                        .when(is_current, |el| {
                                            el.child(
                                                Tag::custom(
                                                    hex(BLUE_SOFT_HEX),
                                                    hex(BLUE_HEX),
                                                    hex(BLUE_HEX),
                                                )
                                                .small()
                                                .child("当前所在"),
                                            )
                                        }),
                                )
                                .children(steps.into_iter().map(|s| {
                                    let checked = self.done_steps.contains(&s.id);
                                    let main = Self::step_is_main(&s);
                                    let sid = s.id.clone();
                                    let text_col = if checked {
                                        hex(TEXT_MUTED_HEX)
                                    } else if s.opt {
                                        hex(TEXT_SECONDARY_HEX)
                                    } else {
                                        hex(TEXT_PRIMARY_HEX)
                                    };
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            Checkbox::new(SharedString::from(format!(
                                                "step-{}",
                                                s.id
                                            )))
                                            .checked(checked)
                                            .on_click(cx.listener(
                                                move |this, on: &bool, _, cx| {
                                                    if *on {
                                                        this.done_steps.insert(sid.clone());
                                                    } else {
                                                        this.done_steps.remove(&sid);
                                                    }
                                                    save_campaign_done(&this.done_steps);
                                                    cx.notify();
                                                },
                                            )),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(14.0))
                                                .text_color(text_col)
                                                .when(checked, |d| d.line_through())
                                                .child(s.text.clone()),
                                        )
                                        .when(main, |row| {
                                            row.child(
                                                Tag::custom(
                                                    hex(ORANGE_BG_HEX),
                                                    hex(ORANGE_HEX),
                                                    hex(ORANGE_BORDER_HEX),
                                                )
                                                .small()
                                                .child("主线"),
                                            )
                                        })
                                        .children(s.tags.into_iter().map(|tag| {
                                            let (bg, fg) = match tag.k.as_str() {
                                                "perm" => (AMBER_BG_HEX, AMBER_HEX),
                                                "gem" => (BLUE_SOFT_HEX, BLUE_HEX),
                                                "asc" => (PURPLE_BG_HEX, PURPLE_TEXT_HEX),
                                                "craft" => (GREEN_BG_HEX, GREEN_TEXT_HEX),
                                                _ => (BG_SOFT, TEXT_MUTED_HEX),
                                            };
                                            Tag::custom(hex(bg), hex(fg), hex(BORDER_HEX))
                                                .small()
                                                .child(tag.t)
                                        }))
                                }))
                        })),
                )),
            )
    }
}

impl Render for HelperApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some((geo, walk)) = self.pending_ini_sync.take() {
            if !geo.is_empty() {
                self.geo_input
                    .update(cx, |s, cx| s.set_value(geo, window, cx));
            }
            if !walk.is_empty() {
                self.walk_input
                    .update(cx, |s, cx| s.set_value(walk, window, cx));
            }
        }
        v_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .bg(hex(BG_APP))
            .text_color(hex(TEXT_PRIMARY_HEX))
            .on_action(cx.listener(|this, _: &OpenTrade, _, cx| {
                if let Err(e) = open_quick_link("trade") {
                    this.push_log(format!("❌ {}", e));
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &OpenPoe2Db, _, cx| {
                if let Err(e) = open_quick_link("poe2db") {
                    this.push_log(format!("❌ {}", e));
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &OpenFilterBlade, _, cx| {
                if let Err(e) = open_quick_link("filterblade") {
                    this.push_log(format!("❌ {}", e));
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &OpenMaxroll, _, cx| {
                if let Err(e) = open_quick_link("maxroll") {
                    this.push_log(format!("❌ {}", e));
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &OpenPrefs, _, cx| {
                if let Err(e) = open_prefs_dir(&this.game_path) {
                    this.push_log(format!("❌ {}", e));
                    cx.notify();
                }
            }))
            .child(self.render_title_bar(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .p_3()
                    .gap(px(9.0))
                    .when(self.tab != NavTab::Campaign, |el| {
                        el.child(self.render_terminal_bar(cx))
                    })
                    .when(self.watch.needs_repatch, |el| {
                        el.child(self.render_watch_banner(cx))
                    })
                    .child(match self.tab {
                        NavTab::Dashboard => self.render_dashboard(cx).into_any_element(),
                        NavTab::Filters => self.render_filters(cx).into_any_element(),
                        NavTab::Campaign => self.render_campaign(cx).into_any_element(),
                        NavTab::Compat => self.render_compat(cx).into_any_element(),
                    }),
            )
    }
}

// ── Small Pure Layout Helpers ──

fn card_box(cx: &App) -> Div {
    v_flex()
        .bg(cx.theme().group_box)
        .border_1()
        .border_color(cx.theme().border)
        .rounded(px(10.0))
        .p(px(12.0))
}

fn scroll_box(
    id: impl Into<gpui_kit::ElementId>,
    handle: &ScrollHandle,
    scroll_content: Div,
) -> Div {
    let id: gpui_kit::ElementId = id.into();
    let sb_id: gpui_kit::ElementId = (id.clone(), "scrollbar").into();
    div()
        .size_full()
        .relative()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .id(id)
                .size_full()
                .overflow_y_scroll()
                .track_scroll(handle)
                .child(scroll_content),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .child(Scrollbar::vertical(handle).id(sb_id).viewport_from_layout()),
        )
}

fn section_title(title: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(15.0))
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .text_color(hex(TEXT_PRIMARY_HEX))
        .child(title.into())
}

fn group_break() -> Div {
    div().h(px(8.0))
}

fn switch_tile(
    id: impl Into<gpui_kit::ElementId>,
    title: &'static str,
    sub: &'static str,
    checked: bool,
    enabled: bool,
    on_toggle: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Div {
    switch_tile_accent(id, title, sub, checked, enabled, BLUE_HEX, on_toggle)
}

fn switch_tile_accent(
    id: impl Into<gpui_kit::ElementId>,
    title: &'static str,
    sub: &'static str,
    checked: bool,
    enabled: bool,
    accent: u32,
    on_toggle: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Div {
    h_flex()
        .flex_1()
        .min_w_0()
        .justify_between()
        .items_center()
        .gap_2()
        .bg(hex(BG_SOFT))
        .border_1()
        .border_color(hex(BORDER_HEX))
        .rounded(px(8.0))
        .px(px(10.0))
        .py(px(7.0))
        .hover(|s| s.border_color(hex(BORDER_STRONG_HEX)))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .text_color(hex(if enabled {
                            TEXT_PRIMARY_HEX
                        } else {
                            TEXT_MUTED_HEX
                        }))
                        .text_ellipsis()
                        .child(title),
                )
                .when(!sub.is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(px(12.0))
                            .text_color(hex(TEXT_MUTED_HEX))
                            .text_ellipsis()
                            .child(sub),
                    )
                }),
        )
        .child(
            Switch::new(id)
                .small()
                .checked(checked)
                .disabled(!enabled)
                .color(hex(accent))
                .on_click(on_toggle),
        )
}

fn quick_menu_row(label: &'static str) -> Div {
    div()
        .h(px(32.0))
        .flex()
        .items_center()
        .text_size(px(14.0))
        .text_color(hex(TEXT_PRIMARY_HEX))
        .child(label)
}

fn preset_btn(
    id: &'static str,
    label: &'static str,
    enabled: bool,
    highlight: bool,
    active_style: ButtonCustomVariant,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let b = Button::new(id)
        .h(px(32.0))
        .px_3()
        .rounded(px(8.0))
        .flex_1()
        .disabled(!enabled)
        .label(label)
        .on_click(on_click);
    if highlight && enabled {
        b.custom(active_style).outline()
    } else {
        b.outline()
    }
}

fn log_color(line: &str) -> Hsla {
    if line.starts_with('❌') || line.contains("OVERALL: FAIL") {
        hex(RED_HEX)
    } else if line.starts_with("✅") || line.contains("OVERALL: PASS") {
        hex(GREEN_TEXT_HEX)
    } else if line.starts_with("⚠️") || line.starts_with("⚠") {
        hex(AMBER_HEX)
    } else if line.starts_with('$') || line.starts_with('›') || line.starts_with('[') {
        hex(BLUE_HEX)
    } else {
        hex(TEXT_SECONDARY_HEX)
    }
}
