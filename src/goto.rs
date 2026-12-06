//! Edit → Go To…: jump to a line number.

use gpui::{Context, Focusable, Window, div, prelude::*};

use crate::{
    app::{GoTo, Notepad},
    dialog::{self, Modal},
    theme::ActiveTheme,
};

/// Parse what was typed against a note of `lines` lines.
pub fn parse_line(input: &str, lines: usize) -> Result<usize, String> {
    match input.trim().parse::<usize>() {
        Ok(n) if (1..=lines).contains(&n) => Ok(n),
        Ok(_) => Err(format!("This note has {lines} line{}.", if lines == 1 { "" } else { "s" })),
        Err(_) => Err("Type a whole number.".into()),
    }
}

impl Notepad {
    pub(crate) fn go_to_action(&mut self, _: &GoTo, window: &mut Window, cx: &mut Context<Self>) {
        let (line, _) = self.editor.read(cx).line_col();
        self.go_to.error = None;
        self.go_to.field.update(cx, |f, cx| f.set_field_text(&line.to_string(), cx));
        self.open_modal(Modal::GoTo, window, cx);
        window.focus(&self.go_to.field.focus_handle(cx), cx);
    }

    pub(crate) fn go_to_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.editor.read(cx).line_count();
        match parse_line(self.go_to.field.read(cx).text(), lines) {
            Ok(line) => {
                self.change_markdown_mode(crate::markdown::Mode::Source, false, cx);
                self.editor.update(cx, |e, cx| e.go_to_line(line, cx));
                self.close_modal(window, cx);
            }
            Err(message) => {
                self.go_to.error = Some(message.into());
                cx.notify();
            }
        }
    }

    pub(crate) fn render_go_to(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *cx.theme();
        let focused = self.go_to.field.focus_handle(cx).is_focused(window);
        let lines = self.editor.read(cx).line_count();
        dialog::panel(&t, "go-to", &self.dialog_focus, 300., "Go To Line")
            .child(
                div()
                    .text_color(t.text_muted)
                    .child(format!("Line number (1–{lines}):")),
            )
            .child(dialog::field(&t, focused).child(self.go_to.field.clone()))
            .child(dialog::error_line(&t, self.go_to.error.clone()))
            .child(
                dialog::footer()
                    .child(
                        dialog::button(&t, "go-to-ok", "Go To", true)
                            .on_click(cx.listener(|app, _, window, cx| app.go_to_submit(window, cx))),
                    )
                    .child(
                        dialog::button(&t, "go-to-cancel", "Cancel", false)
                            .on_click(cx.listener(|app, _, window, cx| app.close_modal(window, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_line_numbers() {
        assert_eq!(parse_line(" 3 ", 10), Ok(3));
        assert_eq!(parse_line("10", 10), Ok(10));
        assert!(parse_line("0", 10).is_err());
        assert_eq!(parse_line("11", 1), Err("This note has 1 line.".into()));
        assert_eq!(parse_line("x", 10), Err("Type a whole number.".into()));
    }
}
