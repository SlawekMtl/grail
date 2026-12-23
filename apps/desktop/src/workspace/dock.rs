use gpui::{
    AnyElement, App, Background, BoxShadow, Div, Hsla, Pixels, Stateful, Window, div,
    linear_color_stop, linear_gradient, point, prelude::*, px, rgb, svg,
};

use super::navigation::Route;
use crate::ui::a11y::Accessible;
use crate::ui::theme::{Theme, is_dark, radius};

const FIELD_HEIGHT: f32 = 40.;
const BAR_MAX_WIDTH: f32 = 640.;
const BAR_MARGIN: f32 = 16.;
const FLOATING_BOTTOM: f32 = 12.;
const HOME_LIFT: f32 = 6.;

fn shadow(y: f32, blur: f32, alpha: f32) -> BoxShadow {
    BoxShadow {
        color: gpui::black().opacity(alpha),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    }
}

fn gradient(top: u32, bottom: u32) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(rgb(top), 0.),
        linear_color_stop(rgb(bottom), 1.),
    )
}

fn relief(edge: Hsla, highlight: Hsla, dark: bool) -> (Vec<BoxShadow>, Vec<BoxShadow>) {
    let inset = |y: f32, color: Hsla| BoxShadow {
        color,
        offset: point(px(0.), px(y)),
        blur_radius: px(0.),
        spread_radius: px(0.),
        inset: true,
    };
    let raised = vec![
        inset(1., highlight),
        inset(-1., edge.opacity(0.2)),
        BoxShadow {
            color: edge.opacity(if dark { 0.5 } else { 0.25 }),
            offset: point(px(0.), px(1.)),
            blur_radius: px(1.),
            spread_radius: px(0.),
            inset: false,
        },
        shadow(6., 20., if dark { 0.32 } else { 0.1 }),
    ];
    let sunk = vec![
        inset(1., edge.opacity(0.25)),
        shadow(1., 2., if dark { 0.3 } else { 0.08 }),
    ];
    (raised, sunk)
}

/// The record (or stop) button floating at the bottom of the home screen and of a note.
pub fn dock_button(
    id: &'static str,
    label: crate::i18n::LocalizedText,
    live: bool,
    enabled: bool,
    shortcut: Option<String>,
    window: &Window,
) -> Stateful<Div> {
    let dark = is_dark(window);
    let (rest, hover, pressed, edge, text) = match (live, dark) {
        (false, false) => (
            gradient(0xfff3c6, 0xfcda86),
            gradient(0xfff6cd, 0xffe196),
            gradient(0xf9d783, 0xfce39f),
            rgb(0xb45309),
            Theme::light().foreground,
        ),
        (false, true) => (
            gradient(0xf5dc98, 0xe8be62),
            gradient(0xf8e3a6, 0xedc671),
            gradient(0xe3b95a, 0xf0d28a),
            rgb(0x78350f),
            Theme::light().foreground,
        ),
        (true, _) => (
            gradient(0xdc2626, 0xb91c1c),
            gradient(0xdc2626, 0xc52121),
            gradient(0xb91c1c, 0xa51818),
            rgb(0x7f1d1d),
            gpui::white(),
        ),
    };
    let edge = Hsla::from(edge);
    let (raised, sunk) = relief(
        edge,
        gpui::white().opacity(if live { 0.25 } else { 0.7 }),
        dark,
    );
    let (glyph, size) = if live {
        (
            div()
                .size(px(10.))
                .rounded(px(2.))
                .bg(text)
                .into_any_element(),
            12.,
        )
    } else {
        (
            svg()
                .path("workspace/Mic01Icon.svg")
                .size(px(16.))
                .flex_none()
                .text_color(text)
                .into_any_element(),
            16.,
        )
    };
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .a11y_button(label.text)
        .a11y_disabled_language(!enabled, label.locale)
        .flex_shrink_0()
        .min_h(px(FIELD_HEIGHT))
        .pl(px(14.))
        .pr_4()
        .rounded(radius::LG)
        .border_1()
        .border_color(edge.opacity(if dark { 0.6 } else { 0.35 }))
        .bg(rest)
        .shadow(raised)
        .flex()
        .items_center()
        .gap_2()
        .text_sm()
        .line_height(px(20.))
        .font_weight(crate::ui::theme::MEDIUM)
        .text_color(text)
        .map(|button| {
            if enabled {
                button
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .active(move |style| style.bg(pressed).shadow(sunk))
            } else {
                button.opacity(0.5)
            }
        })
        .child(
            div()
                .relative()
                .size(px(size))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(glyph),
        )
        .child(div().min_w_0().truncate().child(label.text))
        .when_some(shortcut, |button, keys| {
            button
                .aria_keyshortcuts(keys.clone())
                .tooltip(crate::ui::components::tooltip(keys))
        })
}

/// Space the floating dock covers at the bottom of the home timeline.
pub fn home_inset() -> f32 {
    FLOATING_BOTTOM + HOME_LIFT + FIELD_HEIGHT
}

/// Space a note leaves below its content so the floating dock does not cover it.
pub fn overlay_inset(overlay: &Option<AnyElement>) -> Pixels {
    if overlay.is_some() { px(80.) } else { px(0.) }
}

/// Floats the dock button at the bottom of the home screen and of notes.
pub fn overlay(route: &Route, button: Option<Stateful<Div>>, _: &App) -> Option<AnyElement> {
    if !matches!(route, Route::Home | Route::Session(_)) {
        return None;
    }
    let button = button?;
    let lift = if matches!(route, Route::Home) {
        px(HOME_LIFT)
    } else {
        px(0.)
    };
    Some(
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .justify_end()
            .items_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(BAR_MAX_WIDTH + 2. * BAR_MARGIN))
                    .px(px(BAR_MARGIN))
                    .pt_2()
                    .pb(px(FLOATING_BOTTOM) + lift)
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .block_mouse_except_scroll()
                            .child(button.max_w_full().rounded(radius::FULL)),
                    ),
            )
            .into_any_element(),
    )
}
