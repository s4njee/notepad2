//! Modal dialogs (About, Go To, Font): one open at a time, over a dimmed window. Enter
//! confirms and Esc cancels whichever is open; the backdrop swallows clicks.

use gpui::{
    AnyElement, Context, ElementId, Entity, FocusHandle, FontWeight, KeyBinding, MouseButton,
    SharedString, Stateful, Window, actions, deferred, div, prelude::*, px, svg,
};

use crate::{
    app::Notepad,
    editor::{Editor, EditorEvent},
    theme::{ActiveTheme, Bevel, Theme},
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
    Settings,
    Markdown,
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
                        Modal::Markdown => &mut app.markdown_field,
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
            Some(Modal::Markdown) => self.markdown_submit(window, cx),
            Some(Modal::Settings) => self.close_modal(window, cx),
            None => {}
        }
    }

    fn dialog_cancel(&mut self, _: &DialogCancel, window: &mut Window, cx: &mut Context<Self>) {
        self.close_modal(window, cx);
    }

    fn dialog_step(&mut self, step: isize, cx: &mut Context<Self>) {
        match self.modal {
            Some(Modal::Font) => self.font_step(step, cx),
            Some(Modal::Settings) => self.settings_step(step, cx),
            _ => {}
        }
    }

    pub(crate) fn dialog_handlers<E: InteractiveElement>(&self, root: E, cx: &mut Context<Self>) -> E {
        root.on_action(cx.listener(Self::dialog_confirm))
            .on_action(cx.listener(Self::dialog_cancel))
            .on_action(cx.listener(|app, _: &DialogUp, _, cx| app.dialog_step(-1, cx)))
            .on_action(cx.listener(|app, _: &DialogDown, _, cx| app.dialog_step(1, cx)))
    }

    pub(crate) fn render_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *cx.theme();
        let panel = match self.modal? {
            Modal::About => self.render_about(cx).into_any_element(),
            Modal::GoTo => self.render_go_to(window, cx).into_any_element(),
            Modal::Font => self.render_font_dialog(cx).into_any_element(),
            Modal::Rename => self.render_rename(window, cx).into_any_element(),
            Modal::Markdown => self.render_markdown_dialog(cx).into_any_element(),
            Modal::Settings => self.render_settings(cx).into_any_element(),
        };
        Some(
            deferred(
                div()
                    .id("modal-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(t.backdrop)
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

/// A dialog's panel: focusable, with the Dialog key context and a title. Classic draws
/// it as a Windows dialog: raised grey frame and a navy caption.
pub fn panel(t: &Theme, id: &'static str, focus: &FocusHandle, width: f32, title: &'static str) -> Stateful<gpui::Div> {
    let panel = div()
        .id(id)
        .key_context(KEY_CONTEXT)
        .track_focus(focus)
        .relative()
        .w(px(width))
        .flex()
        .flex_col()
        .gap(px(6.))
        .bg(t.panel_bg)
        .font_family(t.ui_font)
        .text_size(px(t.type_control))
        .text_color(t.text);
    if t.classic {
        let caption = div()
            .mx(px(-11.))
            .mb(px(8.))
            .h(px(18.))
            .px(px(4.))
            .flex()
            .items_center()
            .bg(t.title_background(true))
            .text_color(t.title_text)
            .font_weight(FontWeight::BOLD)
            .child(title);
        t.bevel(panel.pt(px(3.)).px(px(14.)).pb(px(14.)).child(caption), Bevel::Window)
    } else {
        panel
            .p(px(20.))
            .border_1()
            .border_color(t.divider)
            .rounded(px(t.radius_card))
            .shadow(t.drop_shadow(16., 32.))
            .child(
                div()
                    .pb(px(6.))
                    .text_size(px(t.type_dialog_title))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text_strong)
                    .child(title),
            )
    }
}

/// A push button; `primary` is the default button (the accent colour, or in classic the
/// grey button with a black outline).
pub fn button(t: &Theme, id: impl Into<ElementId>, label: impl Into<SharedString>, primary: bool) -> Stateful<gpui::Div> {
    let button = div()
        .id(id.into())
        .relative()
        .h(px(t.height_control))
        .min_w(px(if t.classic { 75. } else { 0. }))
        .px(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(t.radius_control))
        .child(label.into());
    if t.classic {
        let button = button.bg(t.control_bg).text_color(t.text);
        let button = t.bevel(if primary { button.p(px(1.)) } else { button }, Bevel::Raised);
        if primary { button.border_1().border_color(t.focus) } else { button }
    } else if primary {
        button.font_weight(FontWeight::MEDIUM).bg(t.accent).hover(|d| d.bg(t.accent_hover)).text_color(t.on_accent)
    } else {
        button
            .font_weight(FontWeight::MEDIUM)
            .bg(t.control_bg)
            .border_1()
            .border_color(t.control_border)
            .hover(|d| d.bg(t.control_hover))
            .text_color(t.text)
    }
}

/// The row of buttons at the bottom right of a dialog.
pub fn footer() -> gpui::Div {
    div().pt(px(12.)).flex().justify_end().gap(px(8.))
}

/// The line under a field where its error appears; it keeps its height when empty.
pub fn error_line(t: &Theme, error: Option<SharedString>) -> gpui::Div {
    div().h(px(16.)).text_size(px(t.type_meta)).text_color(t.danger).children(error)
}

/// A box around a single-line [`crate::editor::Editor`]: lit when focused, or in classic a
/// sunken white well.
pub fn field(t: &Theme, focused: bool) -> gpui::Div {
    let field = div().relative().h(px(t.height_control)).overflow_hidden().bg(t.field_bg);
    if t.classic {
        t.bevel(field.p(px(2.)), Bevel::Sunken)
    } else {
        field
            .rounded(px(t.radius_control))
            .border_1()
            .border_color(if focused { t.focus } else { t.control_border })
    }
}

/// A checkbox with its label; classic draws the sunken white box with a black tick.
pub fn checkbox(t: &Theme, id: impl Into<ElementId>, label: &'static str, checked: bool) -> Stateful<gpui::Div> {
    let size = if t.classic { 13. } else { 16. };
    let box_ = div()
        .relative()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center();
    let box_ = if t.classic {
        t.bevel(box_.bg(t.field_bg), Bevel::Sunken)
            .when(checked, |d| d.child(svg().path("icons/check.svg").size(px(11.)).text_color(t.text)))
    } else {
        box_.rounded(px(t.radius_control))
            .border_1()
            .border_color(if checked { t.accent } else { t.control_border })
            .bg(if checked { t.accent } else { t.control_bg })
            .when(checked, |d| d.child(svg().path("icons/check.svg").size(px(12.)).text_color(t.on_accent)))
    };
    div().id(id.into()).flex().items_center().gap(px(8.)).py(px(3.)).child(box_).child(label)
}
