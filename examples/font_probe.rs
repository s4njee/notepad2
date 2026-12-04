//! Shows the bundled font at each weight the UI uses, to check GPUI picks the right faces.
//! `cargo run --example font_probe`

use gpui::{
    App, AppContext, Bounds, Context, FontWeight, IntoElement, ParentElement, Render, Styled,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, size,
};
use notepad2::{assets, theme};

struct Probe;

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use theme::{c, colors};
        let row = |weight: FontWeight, label: &str| {
            div().font_weight(weight).child(format!("{label} — Grocery list 09:41"))
        };
        div()
            .size_full()
            .bg(c(colors::BG_APP))
            .text_color(c(colors::TEXT_BODY))
            .font_family(theme::SANS)
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .text_size(px(20.))
            .child(row(FontWeight::NORMAL, "Inter 400 Regular"))
            .child(row(FontWeight::MEDIUM, "Inter 500 Medium"))
            .child(row(FontWeight::SEMIBOLD, "Inter 600 SemiBold"))
    }
}

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        assets::load_fonts(cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(640.), px(200.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Font probe".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |_, cx| cx.new(|_| Probe),
        )
        .unwrap();
    });
}
