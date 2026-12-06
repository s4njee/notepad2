//! Help → About Notepad2.

use gpui::{Context, div, prelude::*, px};

use crate::{
    app::{About, Notepad},
    dialog::{self, Modal},
    theme::ActiveTheme,
};

impl Notepad {
    pub(crate) fn show_about(&mut self, _: &About, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.open_modal(Modal::About, window, cx);
    }

    pub(crate) fn render_about(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *cx.theme();
        let muted = |text: &'static str| div().text_color(t.text_muted).child(text);
        dialog::panel(&t, "about", &self.dialog_focus, 340., "Notepad2")
            .child(muted(concat!("Version ", env!("CARGO_PKG_VERSION"))))
            .child(div().h(px(4.)))
            .child("A Markdown notepad that keeps every note timestamped and saves as you type.")
            .child(div().h(px(4.)))
            .child(muted("Built with GPUI. Themes from Blackbird and mkit."))
            .child(muted("Inter typeface by Rasmus Andersson (SIL OFL 1.1)."))
            .child(dialog::footer().child(
                dialog::button(&t, "about-ok", "OK", true)
                    .on_click(cx.listener(|app, _, window, cx| app.close_modal(window, cx))),
            ))
    }
}
