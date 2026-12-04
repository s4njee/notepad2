//! The status bar: save state on the left; Ln/Col, encoding and zoom on the right.

use gpui::{IntoElement, div, prelude::*, px};
use jiff::tz::TimeZone;

use crate::{
    app::{Notepad, SaveStatus, tabular},
    theme::{c, colors, values},
};

impl Notepad {
    pub(crate) fn render_status_bar(&self) -> impl IntoElement + use<> {
        let (dot, label) = match &self.status {
            SaveStatus::Idle => (None, "New note".to_owned()),
            SaveStatus::Saving => (Some(colors::ACCENT_TEXT_INDIGO), "Saving…".to_owned()),
            SaveStatus::Saved(at) => {
                let at = at.to_zoned(TimeZone::system()).strftime("%H:%M").to_string();
                (Some(colors::PROGRESS_COMPLETE), format!("Saved · edited {at}"))
            }
            SaveStatus::Failed(e) => (Some(colors::STATUS_ERROR), format!("Couldn't save: {e}")),
        };
        let failed = matches!(self.status, SaveStatus::Failed(_));
        let (dot, label) = match &self.notice {
            Some(notice) => (None, notice.to_string()),
            None => (dot, label),
        };
        let (line, col) = self.line_col;
        let cell = |text: String| {
            div()
                .h_full()
                .px(px(12.))
                .flex()
                .items_center()
                .border_l_1()
                .border_color(c(colors::BORDER_DEFAULT))
                .child(text)
        };

        div()
            .h(px(values::HEIGHT_STATUS_BAR))
            .flex_shrink_0()
            .flex()
            .items_center()
            .bg(c(colors::BG_CHROME))
            .border_t_1()
            .border_color(c(colors::BORDER_DEFAULT))
            .text_size(px(values::TYPE_META))
            .text_color(c(colors::TEXT_MUTED))
            .font_features(tabular())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when_some(dot, |e, color| {
                        e.child(div().size(px(6.)).rounded_full().bg(c(color)))
                    })
                    .child(
                        div()
                            .truncate()
                            .when(failed, |e| e.text_color(c(colors::STATUS_ERROR)))
                            .child(label),
                    ),
            )
            .child(cell(format!("Ln {line}, Col {col}")))
            .child(cell("UTF-8".into()))
            .child(cell(format!("{}%", self.settings.zoom)))
    }
}
