use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, BoxShadow, ClickEvent, Context, Div, ElementId, Hsla,
    InteractiveElement, IntoElement, ParentElement, Render, Stateful, StatefulInteractiveElement,
    Styled, Transformation, Window, div, img, linear_color_stop, linear_gradient, percentage,
    point, prelude::FluentBuilder, px, relative, rgb,
};

use super::OnboardingView;
use crate::{
    i18n,
    meeting::claude_code,
    product::{controls::icon, providers::TranscriptionModel},
    ui::{
        a11y::Accessible,
        theme::{Theme, radius, system_font, theme},
    },
};

const RED_500: u32 = 0xfb2c36;
const GREEN_400: u32 = 0x34d399;
const GREEN_600: u32 = 0x059669;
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

fn secondary_button(id: impl Into<ElementId>, colors: &Theme) -> Stateful<Div> {
    button(id)
        .py_2()
        .border_1()
        .border_color(colors.input)
        .bg(colors.background)
        .text_color(colors.foreground)
        .hover(|style| style.bg(colors.accent))
}

fn success(colors: &Theme) -> Hsla {
    rgb(if colors.background.l < 0.5 {
        GREEN_400
    } else {
        GREEN_600
    })
    .into()
}

fn owned(text: i18n::LocalizedText) -> (String, &'static str) {
    (text.text.to_owned(), text.locale)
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

    fn status_line(
        &self,
        id: &'static str,
        (text, locale): (String, &'static str),
        ready: bool,
        colors: &Theme,
    ) -> AnyElement {
        div()
            .id(id)
            .a11y_status_language(text.clone(), false, locale)
            .flex()
            .items_center()
            .gap_2()
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(if ready {
                success(colors)
            } else {
                colors.muted_foreground
            })
            .when(ready, |line| {
                line.child(icon(
                    "product/CheckmarkCircle02Icon.svg",
                    16.,
                    success(colors),
                ))
            })
            .child(text)
            .into_any_element()
    }

    fn transcription_section(&self, colors: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let status = match self.transcription.read(cx).transcription_model() {
            TranscriptionModel::Loading => None,
            TranscriptionModel::Unselected => Some(self.status_line(
                "onboarding-transcription-status",
                owned(i18n::t_resolved("Pick a Whisper model above.", cx)),
                false,
                colors,
            )),
            TranscriptionModel::NotDownloaded { model, label } => {
                let (text, locale) = i18n::tf_resolved("Download {0}", &[("0", &label)], cx);
                Some(
                    secondary_button("onboarding-download", colors)
                        .a11y_button(text.clone())
                        .a11y_language(locale)
                        .when(self.live, |button| {
                            button.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.download(model.clone(), cx)
                            }))
                        })
                        .child(icon("product/Download01Icon.svg", 16., colors.foreground))
                        .child(text)
                        .into_any_element(),
                )
            }
            TranscriptionModel::Downloading { label, percent } => Some(self.status_line(
                "onboarding-transcription-status",
                match percent {
                    Some(percent) => i18n::tf_resolved(
                        "Downloading {0}: {1}%",
                        &[("0", &label), ("1", &percent.to_string())],
                        cx,
                    ),
                    None => i18n::tf_resolved("Downloading {0}", &[("0", &label)], cx),
                },
                false,
                colors,
            )),
            TranscriptionModel::Ready { label } => Some(self.status_line(
                "onboarding-transcription-status",
                i18n::tf_resolved("{0} is downloaded and ready.", &[("0", &label)], cx),
                true,
                colors,
            )),
        };
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap_4()
            .child(div().w_full().child(self.transcription.clone()))
            .children(status)
            .into_any_element()
    }

    fn summaries_section(&self, colors: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let column = div().flex().flex_col().items_start().gap_4();
        if self.state.claude_installed {
            let ready = i18n::t_resolved("Claude Code is installed and ready.", cx);
            return column
                .child(div().w_full().child(self.summaries.clone()))
                .child(self.status_line("onboarding-summaries-status", owned(ready), true, colors))
                .into_any_element();
        }
        let missing = i18n::t_resolved(claude_code::NOT_INSTALLED, cx);
        let check = i18n::t_resolved("Check again", cx);
        column
            .child(self.status_line("onboarding-summaries-status", owned(missing), false, colors))
            .child(
                secondary_button("onboarding-check-claude", colors)
                    .a11y_button(check.text)
                    .a11y_language(check.locale)
                    .when(self.live, |button| {
                        button.on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.check_claude(cx)),
                        )
                    })
                    .child(icon("product/RefreshIcon.svg", 16., colors.foreground))
                    .child(check.text),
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
                let failed = i18n::t_resolved("Couldn't open Grail. Please try again.", cx);
                column.child(
                    text(14., 20.)
                        .id("onboarding-finish-failed")
                        .a11y_status_language(failed.text, true, failed.locale)
                        .text_color(rgb(RED_500))
                        .child(failed.text),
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
        let sections = [
            (
                "Transcription",
                "Choose the Whisper model that transcribes your meetings on this computer.",
                self.transcription_section(&colors, cx),
            ),
            (
                "Summaries",
                "Summaries are written by the Claude Code CLI on this computer.",
                self.summaries_section(&colors, cx),
            ),
            (
                "Ready to go",
                "You can change these choices later in Settings.",
                self.finish_section(&colors, cx),
            ),
        ]
        .map(|(title, description, content)| {
            let description = i18n::t(description, cx).into_any_element();
            self.section(title, description, &colors, cx, content)
        });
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
            .child(div().relative().h(px(48.)).flex_none())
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
                    .children(sections),
            )
    }
}
