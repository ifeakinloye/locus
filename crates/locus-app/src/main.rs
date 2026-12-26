#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod ai_bridge;
mod app;
mod appearance_ui;
mod batch_cost;
mod builtin_card;
mod builtin_local;
mod cli;
mod color;
mod commands;
mod drag;
mod export;
mod island;
mod lens_swipe;
mod library_folder;
mod mac;
mod modals;
mod note;
mod onboarding;
mod onboarding_blur;
mod page_cache;
mod page_layout;
mod pdf_loader;
mod pdf_stage;
mod pdf_trash;
mod project_drag;
mod projects;
mod provider_card;
mod provider_limits;
mod right_tray;
mod screeners;
mod session;
mod sidebar;
mod speech;
mod swipe;
mod theme;
mod thinking;
mod tutorial;
mod ui;
#[cfg(test)]
mod ui_tests;
mod updater;
mod workspace;

use std::time::Instant;

#[cfg(target_os = "macos")]
use gpui::point;
use gpui::{
    App, AppContext, Bounds, TaskExt, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowOptions, px, size,
};
use gpui_component::Root;
use gpui_platform::application;

use crate::app::LocusApp;
use crate::cli::CliConfig;
use crate::session::Session;
use crate::ui::AppAssets;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some(updater::FINISH_UPDATE_ARG) {
        if let (Some(pid), Some(staged), Some(target)) = (
            args.get(2).and_then(|p| p.parse::<u32>().ok()),
            args.get(3).map(std::path::PathBuf::from),
            args.get(4).map(std::path::PathBuf::from),
        ) {
            if let Err(err) = updater::run_finish_update_helper(pid, &staged, &target) {
                eprintln!("locus update helper failed: {err}");
                std::process::exit(1);
            }
            return;
        }
        eprintln!("invalid --finish-update arguments");
        std::process::exit(2);
    }

    let process_start = Instant::now();
    let config = CliConfig::from_env();

    // Read the library while the system starts the app, and pick it up when the window opens.
    let source = config.source.clone();
    let session = std::thread::spawn(move || Session::open(&source));

    application()
        .with_assets(AppAssets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            app::bind_keys(cx);
            app::set_app_menus(cx);

            let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
            #[cfg(target_os = "macos")]
            let (titlebar, window_background) = (
                Some(TitlebarOptions {
                    title: Some("Locus".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(14.), px(14.))),
                }),
                WindowBackgroundAppearance::Blurred,
            );
            #[cfg(not(target_os = "macos"))]
            let (titlebar, window_background) = (
                Some(TitlebarOptions {
                    title: Some("Locus".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                WindowBackgroundAppearance::Opaque,
            );
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar,
                window_background,
                window_min_size: Some(size(px(960.), px(640.))),
                ..Default::default()
            };

            cx.open_window(options, move |window, cx| {
                let session = session.join().expect("opening the library does not panic");
                let fetch_accounts = !config.bench;
                let view = cx.new(|cx| LocusApp::new(config, session, process_start, window, cx));
                if fetch_accounts {
                    view.update(cx, |app, cx| {
                        app.load_cached_provider_models();
                        app.refresh_provider_auth(cx);
                        app.refresh_provider_models(cx);
                    });
                }
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach_and_log_err(cx);

            cx.activate(true);
        });
}
