//! Modal dialogs (About, Go To, Font): one open at a time, over a dimmed window. Enter
//! confirms and Esc cancels whichever is open; the backdrop swallows clicks.

use gpui::{
    AnyElement, BoxShadow, Context, ElementId, Entity, FocusHandle, FontWeight, KeyBinding,
    MouseButton, SharedString, Stateful, Window, actions, deferred, div, prelude::*, px,
};

use crate::{
    app::Notepad,
    editor::{Editor, EditorEvent},
    theme::{self, c, ca, colors, values},
};

actions!(dialog, [DialogConfirm, DialogCancel, DialogUp, DialogDown]);

pub const KEY_CONTEXT: &str = "Dialog";

pub fn key_bindings() -> Vec<KeyBinding> {
    let ctx = Some(KEY_CONTEXT);
    vec![
        KeyBinding::new("enter", DialogConfirm, ctx),
        KeyBinding::new("escape", DialogCancel, ctx),
        KeyBinding::new("up", DialogUp, ctx),
        KeyBinding::new("down", DialogDown, ctx),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modal {
    About,
    GoTo,
    Font,
    Rename,
}

/// A dialog with one text field and a line for its error (Go To, Rename).
pub struct FieldDialog {
    pub field: Entity<Editor>,
    pub error: Option<SharedString>,
}

impl FieldDialog {
    /// The field's Enter submits `modal`; typing clears the error.
    pub fn new(placeholder: &'static str, modal: Modal, window: &mut Window, cx: &mut Context<Notepad>) -> (Self, gpui::Subscription) {
        let field = cx.new(|cx| Editor::single_line(placeholder, cx));
        let subscription = cx.subscribe_in(&field, window, move |app, _, event: &EditorEvent, window, cx| {
            match event {
                EditorEvent::Submit { .. } if app.modal == Some(modal) => app.dialog_submit(window, cx),
                EditorEvent::Changed => {
                    let dialog = match modal {
                        Modal::GoTo => &mut app.go_to,
                        Modal::Rename => &mut app.rename,
                        _ => return,
                    };
                    if dialog.error.take().is_some() {
                        cx.notify();
                    }
                }
                _ => {}
            }
        });
        (FieldDialog { field, error: None }, subscription)
    }
}

impl Notepad {
    pub(crate) fn open_modal(&mut self, modal: Modal, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(window, cx);
        self.modal = Some(modal);
        window.focus(&self.dialog_focus, cx);
        cx.notify();
    }

    pub(crate) fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = None;
        self.focus_editor(window, cx);
        cx.notify();
    }

    fn dialog_confirm(&mut self, _: &DialogConfirm, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog_submit(window, cx);
    }

    pub(crate) fn dialog_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.modal {
            Some(Modal::About) => self.close_modal(window, cx),
            Some(Modal::GoTo) => self.go_to_submit(window, cx),
            Some(Modal::Font) => self.font_apply(window, cx),
            Some(Modal::Rename) => self.rename_submit(window, cx),
            None => {}
        }
    }

    fn dialog_cancel(&mut self, _: &DialogCancel, window: &mut Window, cx: &mut Context<Self>) {
        self.close_modal(window, cx);
    }

    fn dialog_step(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.modal == Some(Modal::Font) {
            self.font_step(step, cx);
        }
    }

    pub(crate) fn dialog_handlers<E: InteractiveElement>(&self, root: E, cx: &mut Context<Self>) -> E {
        root.on_action(cx.listener(Self::dialog_confirm))
            .on_action(cx.listener(Self::dialog_cancel))
            .on_action(cx.listener(|app, _: &DialogUp, _, cx| app.dialog_step(-1, cx)))
            .on_action(cx.listener(|app, _: &DialogDown, _, cx| app.dialog_step(1, cx)))
    }

    pub(crate) fn render_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let panel = match self.modal? {
            Modal::About => self.render_about(cx).into_any_element(),
            Modal::GoTo => self.render_go_to(window, cx).into_any_element(),
            Modal::Font => self.render_font_dialog(cx).into_any_element(),
            Modal::Rename => self.render_rename(window, cx).into_any_element(),
        };
        Some(
            deferred(
                div()
                    .id("modal-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(ca(colors::BG_CANVAS, 0.6))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(panel),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

/// A dialog's panel: focusable, with the Dialog key context and a title.
pub fn panel(id: &'static str, focus: &FocusHandle, width: f32, title: &'static str) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .key_context(KEY_CONTEXT)
        .track_focus(focus)
        .w(px(width))
        .p(px(20.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .bg(c(colors::BG_ELEVATED))
        .border_1()
        .border_color(c(colors::BORDER_MENU_DIVIDER))
        .rounded(px(values::RADIUS_CARD))
        .shadow(vec![BoxShadow::new(px(0.), px(16.), ca(0x000000, 0.55)).blur_radius(px(32.))])
        .text_size(px(values::TYPE_CONTROL))
        .text_color(c(colors::TEXT_BODY))
        .child(
            div()
                .pb(px(6.))
                .text_size(px(values::TYPE_SETTINGS_TITLE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c(colors::TEXT_PRIMARY))
                .child(title),
        )
}

/// A push button; `primary` is the indigo default button.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, primary: bool) -> Stateful<gpui::Div> {
    div()
        .id(id.into())
        .h(px(values::HEIGHT_CONTROL))
        .px(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(values::RADIUS_CONTROL))
        .font_weight(FontWeight::MEDIUM)
        .when(primary, |d| {
            d.bg(c(colors::ACCENT_ALTERNATE_INDIGO))
                .hover(|d| d.bg(c(theme::INDIGO_HOVER)))
                .text_color(c(colors::TEXT_ON_ACCENT_LIGHT))
        })
        .when(!primary, |d| {
            d.bg(c(colors::BG_CONTROL))
                .border_1()
                .border_color(c(colors::BORDER_CONTROL))
                .hover(|d| d.bg(c(colors::BG_CONTROL_ACTIVE)))
                .text_color(c(colors::TEXT_BODY))
        })
        .child(label.into())
}

/// The row of buttons at the bottom right of a dialog.
pub fn footer() -> gpui::Div {
    div().pt(px(12.)).flex().justify_end().gap(px(8.))
}

/// The line under a field where its error appears; it keeps its height when empty.
pub fn error_line(error: Option<SharedString>) -> gpui::Div {
    div()
        .h(px(16.))
        .text_size(px(values::TYPE_META))
        .text_color(c(colors::STATUS_ERROR))
        .children(error)
}

/// A bordered box around a single-line [`crate::editor::Editor`], lit when focused.
pub fn field(focused: bool) -> gpui::Div {
    div()
        .h(px(values::HEIGHT_CONTROL))
        .rounded(px(values::RADIUS_CONTROL))
        .border_1()
        .border_color(c(if focused { colors::ACCENT_TEXT_INDIGO } else { colors::BORDER_CONTROL }))
        .overflow_hidden()
}
