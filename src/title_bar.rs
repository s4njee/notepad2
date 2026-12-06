//! Client-side window decorations: Notepad's title bar (icon, `<note> - Notepad2`,
//! minimize / maximize / close) painted in the theme's colours, and the frame around the
//! window (rounded corners and a shadow, or in classic a raised 3D frame; resize edges).
//!
//! When the compositor insists on server-side decorations, the frame and title bar are left
//! out and only the window title is set.

use gpui::{
    AnyElement, App, Context, CursorStyle, Decorations, FontWeight, HitboxBehavior, MouseButton,
    Pixels, Point, ResizeEdge, Size, Tiling, Window, canvas, div, point, prelude::*, px, svg,
};

use crate::{
    app::{Notepad, Quit},
    theme::{ActiveTheme, Bevel, Theme},
};

/// The shadow (and resize grab area) around a floating window.
const SHADOW: Pixels = px(10.);

impl Notepad {
    /// Wrap the window's content in the client-side frame, if this window has one.
    pub(crate) fn render_frame(&mut self, content: AnyElement, window: &mut Window, cx: &App) -> AnyElement {
        let t = *cx.theme();
        let decorations = window.window_decorations();
        let Decorations::Client { tiling } = decorations else {
            window.set_client_inset(px(0.));
            return div().size_full().child(content).into_any_element();
        };
        window.set_client_inset(if tiling.is_tiled() { px(0.) } else { SHADOW });
        let radius = px(t.radius_window);
        let classic = t.classic;

        div()
            .id("window-frame")
            .size_full()
            .when(!tiling.top, |d| d.pt(SHADOW))
            .when(!tiling.bottom, |d| d.pb(SHADOW))
            .when(!tiling.left, |d| d.pl(SHADOW))
            .when(!tiling.right, |d| d.pr(SHADOW))
            // Resize cursors and grabs in the shadow margin.
            .child(
                canvas(
                    |_, window, _| {
                        let size = window.window_bounds().get_bounds().size;
                        window.insert_hitbox(
                            gpui::Bounds::new(point(px(0.), px(0.)), size),
                            HitboxBehavior::Normal,
                        )
                    },
                    move |_, hitbox, window, _| {
                        let size = window.window_bounds().get_bounds().size;
                        if let Some(edge) = resize_edge(window.mouse_position(), size, tiling) {
                            window.set_cursor_style(resize_cursor(edge), &hitbox);
                        }
                    },
                )
                .size_full()
                .absolute(),
            )
            .on_mouse_move(|_, window, _| window.refresh())
            .on_mouse_down(MouseButton::Left, move |e, window, _| {
                let size = window.window_bounds().get_bounds().size;
                if let Some(edge) = resize_edge(e.position, size, tiling) {
                    window.start_window_resize(edge);
                }
            })
            .child({
                let inner = div()
                    .relative()
                    .size_full()
                    .cursor(CursorStyle::Arrow)
                    .on_mouse_move(|_, _, cx| cx.stop_propagation())
                    .overflow_hidden();
                if classic {
                    // A Windows frame: 3D edge, then a ring of face colour.
                    let inner = inner.bg(t.chrome_bg).when(!tiling.is_tiled(), |d| d.p(px(4.)));
                    t.bevel(inner.child(content), Bevel::Window)
                } else {
                    inner
                        .when(!tiling.is_tiled(), |d| {
                            d.rounded(radius).border_1().border_color(t.border_strong).shadow(t.drop_shadow(2., 8.))
                        })
                        .child(content)
                }
            })
            .into_any_element()
    }

    pub(crate) fn render_title_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *cx.theme();
        let maximized = window.is_maximized();
        let tiled = matches!(window.window_decorations(), Decorations::Client { tiling } if tiling.is_tiled());
        let radius = if tiled { px(0.) } else { px(t.radius_window) };
        let active = window.is_window_active();
        let title = self.title().to_owned();

        let caption_button = |id: &'static str, icon: &'static str, close: bool| {
            let button = div()
                .id(id)
                .group(id)
                .flex()
                .items_center()
                .justify_center()
                // Don't start a window drag from a button.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            if t.classic {
                // Windows 98: small raised grey buttons with black glyphs.
                t.bevel(
                    button
                        .relative()
                        .w(px(16.))
                        .h(px(14.))
                        .bg(t.control_bg)
                        .child(svg().path(icon).size(px(10.)).text_color(t.text)),
                    Bevel::Raised,
                )
            } else {
                let hover_glyph = if close { gpui::white() } else { t.text_strong };
                button
                    .w(px(44.))
                    .h_full()
                    .hover(|d| d.bg(if close { t.close_hover } else { t.control_hover }))
                    .child(
                        svg()
                            .path(icon)
                            .size(px(14.))
                            .text_color(t.text_muted)
                            .group_hover(id, |s| s.text_color(hover_glyph)),
                    )
            }
        };

        div()
            .id("title-bar")
            .h(px(t.height_title))
            .flex_shrink_0()
            .flex()
            .items_center()
            .bg(t.title_background(active))
            .when(!t.classic, |d| d.border_b_1().border_color(t.border_row))
            .rounded_t(radius)
            .pl(px(if t.classic { 3. } else { 10. }))
            .gap(px(if t.classic { 4. } else { 8. }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, _, _, _| app.title_drag = true),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(|app, _, _, _| app.title_drag = false))
            .on_mouse_move(cx.listener(|app, _, window, _| {
                if app.title_drag {
                    app.title_drag = false;
                    window.start_window_move();
                }
            }))
            .on_click(|event, window, _| {
                if event.click_count() == 2 {
                    window.zoom_window();
                }
            })
            .on_mouse_down(MouseButton::Right, |event, window, _| {
                window.show_window_menu(event.position);
            })
            .child(app_icon(&t))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(t.type_control))
                    .text_color(match (t.classic, active) {
                        (true, true) => t.title_text,
                        (true, false) => t.title_text_inactive,
                        (false, true) => t.text_secondary,
                        (false, false) => t.text_faint,
                    })
                    .child(
                        div()
                            .flex()
                            .child(
                                div()
                                    .font_weight(if t.classic { FontWeight::BOLD } else { FontWeight::MEDIUM })
                                    .text_color(if t.classic {
                                        if active { t.title_text } else { t.title_text_inactive }
                                    } else if active {
                                        t.text_strong
                                    } else {
                                        t.text_muted
                                    })
                                    .truncate()
                                    .child(title),
                            )
                            .child(div().flex_shrink_0().child("\u{00a0}- Notepad2")),
                    ),
            )
            .child(
                div()
                    .h_full()
                    .flex()
                    .when(t.classic, |d| d.items_center().pr(px(2.)))
                    .child(
                        caption_button("minimize", "icons/minimize.svg", false)
                            .on_click(|_, window, _| window.minimize_window()),
                    )
                    .child(
                        caption_button("maximize", if maximized { "icons/restore.svg" } else { "icons/maximize.svg" }, false)
                            .on_click(|_, window, _| window.zoom_window()),
                    )
                    .child(
                        caption_button("close", "icons/close.svg", true)
                            .when(t.classic, |d| d.ml(px(2.)))
                            .when(!tiled, |d| d.rounded_tr(radius))
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(Quit), cx)),
                    ),
            )
    }
}

/// Notepad's icon, drawn: a page with a coloured binding and three ruled lines. Classic
/// draws Notepad's own: a white page with a blue binding.
fn app_icon(t: &Theme) -> impl IntoElement {
    let (page, ink, binding) = if t.classic {
        (gpui::white(), gpui::black(), t.title_bg_end)
    } else {
        (t.control_hover, t.text_secondary, t.focus)
    };
    let line = move |w: f32| div().h(px(1.)).w(px(w)).bg(ink);
    div()
        .w(px(14.))
        .h(px(16.))
        .flex_shrink_0()
        .rounded(px(if t.classic { 0. } else { 2. }))
        .bg(page)
        .border_1()
        .border_t(px(3.))
        .border_color(if t.classic { ink } else { binding })
        .when(t.classic, |d| d.border_t(px(3.)))
        .child(
            div()
                .pt(px(1.))
                .pl(px(2.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(line(8.))
                .child(line(8.))
                .child(line(5.)),
        )
}

fn resize_edge(pos: Point<Pixels>, size: Size<Pixels>, tiling: Tiling) -> Option<ResizeEdge> {
    if tiling.is_tiled() {
        return None;
    }
    let top = pos.y < SHADOW && !tiling.top;
    let bottom = pos.y > size.height - SHADOW && !tiling.bottom;
    let left = pos.x < SHADOW && !tiling.left;
    let right = pos.x > size.width - SHADOW && !tiling.right;
    Some(match (top, bottom, left, right) {
        (true, _, true, _) => ResizeEdge::TopLeft,
        (true, _, _, true) => ResizeEdge::TopRight,
        (_, true, true, _) => ResizeEdge::BottomLeft,
        (_, true, _, true) => ResizeEdge::BottomRight,
        (true, ..) => ResizeEdge::Top,
        (_, true, ..) => ResizeEdge::Bottom,
        (_, _, true, _) => ResizeEdge::Left,
        (_, _, _, true) => ResizeEdge::Right,
        _ => return None,
    })
}

fn resize_cursor(edge: ResizeEdge) -> CursorStyle {
    match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}
