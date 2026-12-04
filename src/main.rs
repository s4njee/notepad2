use gpui::{App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use notepad2::{app::Notepad, assets, editor, store::Store};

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

    gpui_platform::application().run(move |cx: &mut App| {
        assets::load_fonts(cx);
        cx.bind_keys(editor::key_bindings());
        cx.bind_keys(notepad2::app::key_bindings());

        let bounds = Bounds::centered(None, size(px(900.), px(600.)), cx);
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(480.), px(320.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Notepad2".into()),
                        ..Default::default()
                    }),
                    app_id: Some("notepad2".into()),
                    ..Default::default()
                },
                |window, cx| {
                    let app = cx.new(|cx| Notepad::new(store, window, cx));
                    let closing = app.clone();
                    window.on_window_should_close(cx, move |_, cx| {
                        closing.update(cx, |app, cx| app.shutdown(cx));
                        cx.quit();
                        true
                    });
                    app
                },
            )
            .expect("open main window");
        window
            .update(cx, |app, window, cx| app.focus_editor(window, cx))
            .ok();
        cx.activate(true);
    });
}
