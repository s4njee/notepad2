#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

use gpui::{
    App, AppContext, Bounds, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowDecorations, WindowOptions, point, px, size,
};
use notepad2::{
    app::Notepad,
    assets, dialog, editor, find, menu_bar,
    settings::{SavedWindow, Settings},
    store::Store,
};

const MIN_WIDTH: f32 = 480.;
const MIN_HEIGHT: f32 = 320.;

/// Where the window opens: where it was last time if that is still on a screen, else
/// centred at the last (or the default) size.
fn initial_bounds(saved: Option<SavedWindow>, cx: &App) -> WindowBounds {
    let Some(w) = saved else {
        return WindowBounds::Windowed(Bounds::centered(None, size(px(920.), px(640.)), cx));
    };
    let wanted = size(px(w.width.max(MIN_WIDTH)), px(w.height.max(MIN_HEIGHT)));
    let at = Bounds::new(point(px(w.x), px(w.y)), wanted);
    let visible = cx.displays().iter().any(|d| d.bounds().intersects(&at));
    let bounds = if visible { at } else { Bounds::centered(None, wanted, cx) };
    if w.maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) }
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("NOTEPAD2_LOG")
                .unwrap_or_else(|_| "warn".into()),
        )
        .init();

    let dir = Store::default_dir();
    let store = match Store::open(&dir) {
        Ok(store) => store,
        Err(e) => {
            eprintln!("notepad2: can't open the notes folder {}: {e}", dir.display());
            std::process::exit(1);
        }
    };
    let settings = Settings::load(&dir);

    gpui_platform::application().with_assets(assets::Assets).run(move |cx: &mut App| {
        assets::load_fonts(cx);
        notepad2::theme::set_theme(settings.theme, cx);
        cx.bind_keys(editor::key_bindings());
        cx.bind_keys(notepad2::app::key_bindings());
        cx.bind_keys(menu_bar::key_bindings());
        cx.bind_keys(dialog::key_bindings());
        cx.bind_keys(find::key_bindings());

        let bounds = initial_bounds(settings.window, cx);
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(bounds),
                    window_min_size: Some(size(px(MIN_WIDTH), px(MIN_HEIGHT))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Notepad2".into()),
                        ..Default::default()
                    }),
                    app_id: Some("notepad2".into()),
                    // Notepad's own title bar, painted in Blackbird colors (src/title_bar.rs).
                    window_decorations: Some(WindowDecorations::Client),
                    window_background: WindowBackgroundAppearance::Transparent,
                    ..Default::default()
                },
                |window, cx| {
                    let app = cx.new(|cx| Notepad::new(store, settings, window, cx));
                    let closing = app.clone();
                    window.on_window_should_close(cx, move |window, cx| {
                        closing.update(cx, |app, cx| app.shutdown(window, cx));
                        cx.quit();
                        true
                    });
                    app
                },
            )
            .expect("open main window");
        let maximized = matches!(bounds, WindowBounds::Maximized(_));
        window
            .update(cx, |app, window, cx| {
                // GPUI's Linux backends open every window unmaximized.
                if maximized && !window.is_maximized() {
                    window.zoom_window();
                }
                app.on_open(window, cx)
            })
            .ok();
        cx.activate(true);
    });
}
