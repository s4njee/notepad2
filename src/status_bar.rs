//! The status bar: save state on the left; Ln/Col, encoding and zoom on the right.

use gpui::{App, IntoElement, div, prelude::*, px};
use jiff::tz::TimeZone;

use crate::{
    app::{Notepad, SaveStatus, tabular},
    theme::{ActiveTheme, Bevel},
};

impl Notepad {
    pub(crate) fn render_status_bar(&self, cx: &App) -> impl IntoElement + use<> {
        let t = *cx.theme();
        let (dot, label) = match &self.status {
            SaveStatus::Idle => (None, "New note".to_owned()),
            SaveStatus::Saving => (Some(t.focus), "Saving…".to_owned()),
            SaveStatus::Saved(at) => {
                let at = at.to_zoned(TimeZone::system()).strftime("%H:%M").to_string();
                (Some(t.success), format!("Saved · edited {at}"))
            }
            SaveStatus::Failed(e) => (Some(t.danger), format!("Couldn't save: {e}")),
        };
        let failed = matches!(self.status, SaveStatus::Failed(_));
        let (dot, label) = match &self.notice {
            Some(notice) => (None, notice.to_string()),
            None => (dot, label),
        };
        let (line, col) = self.line_col;
        // Classic: Windows status bar panes, each sunken, two pixels apart.
        let cell = |text: String| {
            let cell = div().relative().h_full().px(px(12.)).flex().items_center().child(text);
            if t.classic {
                t.bevel(cell.ml(px(2.)).min_w(px(56.)), Bevel::Thin)
            } else {
                cell.border_l_1().border_color(t.border)
            }
        };
        let dot = dot.filter(|_| !t.classic);

        div()
            .h(px(t.height_status_bar))
            .flex_shrink_0()
            .flex()
            .items_center()
            .bg(t.status_bg)
            .when(t.classic, |d| d.p(px(2.)).text_color(t.text))
            .when(!t.classic, |d| d.border_t_1().border_color(t.border).text_color(t.text_muted))
            .text_size(px(t.type_meta))
            .font_features(tabular())
            .child(t.bevel(
                div()
                    .relative()
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when_some(dot, |e, color| {
                        e.child(div().size(px(6.)).rounded_full().bg(color))
                    })
                    .child(
                        div()
                            .truncate()
                            .when(failed, |e| e.text_color(t.danger))
                            .child(label),
                    ),
                Bevel::Thin,
            ))
            .child(cell(format!("Ln {line}, Col {col}")))
            .children(self.editor.read(cx).mode().map(|mode| cell(match mode {
                crate::markdown::Mode::Visual => "Visual".into(),
                crate::markdown::Mode::Source => "Source".into(),
            })))
            .child(cell("UTF-8".into()))
            .child(cell(format!("{}%", self.settings.zoom)))
    }
}
