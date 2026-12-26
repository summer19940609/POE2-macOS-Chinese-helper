mod backend;
mod campaign;
mod config;
mod filters;
mod fullmap;
mod ini;
mod marker_size;
mod ooz;
mod opencc_t2s;
mod patcher;
mod poe_bundle;
mod ui;
mod uimerge;
mod updater;

use gpui_kit::{
    point, px, size, AppContext as _, Bounds, KeyBinding, Menu, MenuItem, TaskExt as _,
    WindowBounds, WindowOptions,
};

gpui_kit::actions!(poe2zh_app, [Quit, CloseWindow]);

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        Activity,
        CircleQuestionMark,
        Download,
        Maximize2,
        Terminal,
        Trash
    ]
);

#[derive(Clone, Copy, Default)]
struct AppAssets;

impl gpui_kit::AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<gpui_kit::SharedString>> {
        let mut out = gpui_kit::assets::Assets.list(path)?;
        out.extend(ExtraIcons.list(path)?);
        Ok(out)
    }
}

fn main() {
    gpui_kit::application().with_assets(AppAssets).run(|cx| {
        gpui_kit::init(cx);
        ui::apply_pale_blue_theme(cx);

        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-w", CloseWindow, None),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &CloseWindow, cx| {
            if let Some(window) = cx.active_window() {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
        });
        cx.set_menus(vec![Menu::new("流放之路 2 汉化助手").items(vec![
            MenuItem::action("关闭窗口", CloseWindow),
            MenuItem::separator(),
            MenuItem::action("退出流放之路 2 汉化助手", Quit),
        ])]);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1080.0), px(773.0)), cx);
        let tb_opts = gpui_kit::component::TitleBar::window_options();
        let mut titlebar = tb_opts.titlebar.unwrap_or_default();
        titlebar.title = Some("流放之路 2 汉化助手".into());
        titlebar.traffic_light_position = Some(point(px(14.0), px(16.0)));

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(960.0), px(701.0))),
            titlebar: Some(titlebar),
            ..tb_opts
        };

        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| ui::HelperApp::new(window, cx))
        })
        .detach_and_log_err(cx);
    });
}
