use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, BoxShadow, ClickEvent, Context, Div, ElementId, Hsla,
    InteractiveElement, IntoElement, ParentElement, Render, Stateful, StatefulInteractiveElement,
    Styled, Transformation, Window, div, img, linear_color_stop, linear_gradient, percentage,
    point, prelude::FluentBuilder, px, relative, rgb,
};

use super::OnboardingView;
use crate::i18n;
use crate::ui::a11y::Accessible;
use crate::{
    product::controls::icon,
    ui::theme::{Theme, radius, system_font, theme},
};

const RED_500: u32 = 0xfb2c36;
const SHADOW: u32 = 0x57534e;
const FRAME: (f32, f32) = (832., 464.);

fn shadow(color: u32, alpha: f32, y: f32, blur: f32, spread: f32) -> BoxShadow {
    BoxShadow {
        color: Hsla::from(rgb(color)).opacity(alpha),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    }
}

fn text(size: f32, line: f32) -> Div {
    div().text_size(px(size)).line_height(px(line))
}

fn spinner(id: impl Into<ElementId>, size: f32, color: Hsla) -> impl IntoElement {
    icon("product/LoaderCircleIcon.svg", size, color).with_animation(
        id,
        Animation::new(Duration::from_secs(1)).repeat(),
        |icon, delta| icon.with_transformation(Transformation::rotate(percentage(delta))),
    )
}

fn button(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .gap_2()
        .px_6()
        .py(px(10.))
        .rounded(radius::FULL)
        .text_size(px(14.))
        .line_height(px(20.))
        .font_weight(crate::ui::theme::MEDIUM)
        .cursor_pointer()
}

fn primary_button(id: impl Into<ElementId>, colors: &Theme) -> Stateful<Div> {
    button(id)
        .border_2()
        .border_color(colors.primary)
        .bg(colors.primary)
        .text_color(colors.primary_foreground)
        .shadow(vec![
            shadow(SHADOW, 0.22, 2., 6., 0.),
            shadow(SHADOW, 0.65, 10., 18., -10.),
        ])
        .hover(|style| style.bg(colors.primary.opacity(0.9)))
}

impl OnboardingView {
    fn section(
        &self,
        title: &'static str,
        description: AnyElement,
        colors: &Theme,
        cx: &mut Context<Self>,
        content: AnyElement,
    ) -> AnyElement {
        let heading_text = i18n::t_resolved(title, cx);
        let header = div()
            .id(title)
            .a11y_heading(heading_text.text, 2)
            .a11y_language(heading_text.locale)
            .flex()
            .items_center()
            .gap_2()
            .mb_3()
            .pt_4()
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .flex_col()
                    .gap_3()
                    .child(
                        div().flex().items_center().gap_2().child(
                            text(20., 28.)
                                .font(crate::ui::theme::heading_font())
                                .text_color(colors.foreground)
                                .child(heading_text.text),
                        ),
                    )
                    .child(
                        text(14., 20.)
                            .text_color(colors.muted_foreground)
                            .child(description),
                    ),
            );
        div()
            .flex_none()
            .child(header)
            .child(div().pt_3().child(content))
            .into_any_element()
    }

    fn final_description(&self, colors: &Theme, cx: &App) -> AnyElement {
        let social = |id: &'static str, path: &'static str, size: f32, url: &'static str| {
            div()
                .id(id)
                .a11y_link(match id {
                    "onboarding-discord" => "Discord",
                    "onboarding-github" => "GitHub",
                    _ => "X",
                })
                .a11y_language(i18n::SOURCE_LOCALE)
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_click(move |_, _, cx: &mut App| cx.open_url(url))
                .child(icon(path, size, colors.muted_foreground))
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_3()
            .gap_y_2()
            .child(i18n::t("Join our community and stay updated:", cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(social(
                        "onboarding-discord",
                        "product/DiscordLogo.svg",
                        18.,
                        "https://anarlog.so/discord",
                    ))
                    .child(social(
                        "onboarding-github",
                        "product/GithubLogo.svg",
                        18.,
                        "https://github.com/fastrepl/anarlog",
                    ))
                    .child(social(
                        "onboarding-x",
                        "product/XLogo.svg",
                        14.,
                        "https://x.com/anarlogapp",
                    )),
            )
            .into_any_element()
    }

    fn finish_section(&self, colors: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let open_grail = i18n::t_resolved("Open Grail", cx);
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .child(
                primary_button("onboarding-finish", colors)
                    .a11y_button(open_grail.text)
                    .a11y_language(open_grail.locale)
                    .py_2()
                    .when(self.state.finishing, |button| {
                        button.opacity(0.7).child(spinner(
                            "onboarding-finish-spinner",
                            16.,
                            colors.primary_foreground,
                        ))
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.finish(cx)))
                    .child(open_grail.text),
            )
            .when(self.state.finish_failed, |column| {
                column.child(
                    text(14., 20.)
                        .text_color(rgb(RED_500))
                        .child(i18n::t("Couldn't open Grail. Please try again.", cx)),
                )
            })
            .into_any_element()
    }

    fn backdrop(&self, window: &Window, colors: &Theme) -> Div {
        let size = window.viewport_size();
        let (width, height) = (f32::from(size.width), f32::from(size.height));
        let scale = (width / FRAME.0).max(height / FRAME.1);
        let (frame_width, frame_height) = (FRAME.0 * scale, FRAME.1 * scale);
        let background = colors.background;
        let fade = |angle: f32, from: f32, to: f32| {
            linear_gradient(
                angle,
                linear_color_stop(background.opacity(from), 0.),
                linear_color_stop(background.opacity(to), 1.),
            )
        };
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .child(
                img("product/OnboardingBackground.png")
                    .absolute()
                    .left(px((width - frame_width) / 2.))
                    .top(px(height - frame_height))
                    .w(px(frame_width))
                    .h(px(frame_height))
                    .opacity(0.28),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .child(div().h(relative(0.5)).bg(fade(0., 0.18, 0.)))
                    .child(div().flex_1().bg(fade(0., 0.08, 0.18))),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(relative(0.84))
                    .flex()
                    .flex_col()
                    .child(div().h(relative(0.42)).bg(fade(180., 1., 0.97)))
                    .child(div().flex_1().bg(fade(180., 0.97, 0.))),
            )
    }
}

impl Render for OnboardingView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = theme(window);
        let muted = colors.muted_foreground;
        let description = self.final_description(&colors, cx);
        let mute_label = i18n::t_resolved(if self.state.muted { "Unmute" } else { "Mute" }, cx);
        let finish = self.finish_section(&colors, cx);
        let section = self.section("Ready to go", description, &colors, cx, finish);
        let backdrop = self.backdrop(window, &colors);
        div()
            .id("onboarding")
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(colors.card)
            .text_color(colors.foreground)
            .font_family(system_font(cx))
            .child(backdrop)
            .child(
                div()
                    .relative()
                    .h(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .pr_3()
                    .pl_12()
                    .child(
                        div()
                            .id("onboarding-mute")
                            .a11y_button(mute_label.text)
                            .a11y_language(mute_label.locale)
                            .p(px(6.))
                            .rounded(radius::FULL)
                            .cursor_pointer()
                            .hover(|style| style.bg(colors.accent))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_muted(cx)))
                            .child(icon(
                                if self.state.muted {
                                    "product/VolumeXIcon.svg"
                                } else {
                                    "product/VolumeHighIcon.svg"
                                },
                                16.,
                                muted,
                            )),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_none()
                    .flex()
                    .items_center()
                    .px_12()
                    .pt_4()
                    .pb_8()
                    .child(
                        text(30., 36.)
                            .font(crate::ui::theme::heading_font())
                            .text_color(colors.foreground)
                            .child(i18n::t("Welcome to Grail", cx)),
                    ),
            )
            .child(
                div()
                    .id("onboarding-sections")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .flex()
                    .flex_col()
                    .gap_4()
                    .px_12()
                    .pb_16()
                    .child(section),
            )
    }
}
