#![cfg_attr(all(target_os = "windows", not(test)), windows_subsystem = "windows")]

use gpui::{
    px, size, AppContext as _, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions,
};
use gpui_component::Root;

mod cleanup_view;
mod date_filter;
mod detail_view;
mod preview;
mod shell;
mod tag_ui;
mod workflows_view;
mod workspace_dialog;
mod workspace_view;

use workspace_view::{RefreshWorkspace, WorkspaceView};

fn main() {
    gpui_platform::application()
        .with_assets(gpui_kit_assets::Assets)
        .run(|cx| {
            gpui_component::init(cx);
            let refresh_key = if cfg!(target_os = "macos") {
                "cmd-r"
            } else {
                "ctrl-r"
            };
            cx.bind_keys([KeyBinding::new(refresh_key, RefreshWorkspace, None)]);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                        None,
                        size(px(1080.), px(720.)),
                        cx,
                    ))),
                    window_min_size: Some(size(px(760.), px(440.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Agent Workspace Manager".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |window, cx| {
                    gpui_component::theme::Theme::sync_system_appearance(Some(window), cx);
                    let view = cx.new(|cx| WorkspaceView::new(window, cx));
                    cx.new(|cx| Root::new(view, window, cx))
                },
            )
            .expect("failed to open the AWM window");
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });
}
