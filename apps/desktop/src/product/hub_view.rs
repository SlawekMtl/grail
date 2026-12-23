use gpui::{AnyElement, Context, Div, Entity, SharedString, Stateful, div, prelude::*, px};

use super::{ProductPane, controls};
use crate::ui::a11y::Accessible;
use crate::ui::theme::Theme;

fn heading(text: crate::i18n::LocalizedText) -> Stateful<Div> {
    div()
        .id(text.text)
        .a11y_heading(text.text, 3)
        .a11y_language(text.locale)
        .text_sm()
        .line_height(px(20.))
        .font(crate::ui::theme::heading_font())
        .child(text.text)
}

fn container(title: crate::i18n::LocalizedText, action: AnyElement) -> Div {
    div()
        .min_w_0()
        .flex()
        .items_start()
        .justify_between()
        .gap_4()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .child(heading(title)),
        )
        .child(div().flex_shrink_0().child(action))
}

fn body() -> Div {
    div().flex().flex_col().gap_8()
}

impl ProductPane {
    pub(super) fn profile(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Entity<super::profile::ProfileCard> {
        if let Some((card, _)) = &self.profile {
            return card.clone();
        }
        let runtime = self.context.runtime.clone();
        let card = cx.new(|cx| super::profile::ProfileCard::new(runtime, cx));
        let observer = cx.observe(&card, |_, _, cx| cx.notify());
        let open = cx.subscribe(&card, |_, _, event: &super::profile::OpenOwnContact, cx| {
            cx.emit(super::OpenContact(event.0.clone()))
        });
        self.profile = Some((card.clone(), [observer, open]));
        card
    }

    pub(super) fn hub_page(&mut self, colors: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        Some(match self.active.id {
            "profile" => {
                let card = self.profile(cx);
                let activity =
                    self.page_links("Activity", &[("insights", "Your insights")], colors, cx);
                body().child(card).child(activity)
            }
            "developers" => body()
                .child(self.page_links(
                    "Connected apps",
                    &[
                        ("calendar", "Calendars"),
                        ("crm", "CRM"),
                        ("imports", "Import notes"),
                        ("automations", "Automations"),
                    ],
                    colors,
                    cx,
                ))
                .children(self.service.clone()),
            "crm" => {
                let view = self
                    .crm
                    .get_or_insert_with(|| cx.new(super::crm::CrmView::new))
                    .clone();
                div().child(view)
            }
            "imports" => {
                let runtime = self.context.runtime.clone();
                let view = self
                    .imports
                    .get_or_insert_with(|| {
                        cx.new(|cx| super::local::imports_view::ImportsView::new(runtime, cx))
                    })
                    .clone();
                div().child(view)
            }
            "insights" => {
                let runtime = self.context.runtime.clone();
                let view = self
                    .insights
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            super::insights::InsightsView::new(
                                runtime,
                                grail_db_app::DEFAULT_USER_ID.into(),
                                cx,
                            )
                        })
                    })
                    .clone();
                div().child(view)
            }
            _ => return None,
        })
    }

    fn page_links(
        &self,
        heading: &'static str,
        links: &[(&'static str, &'static str)],
        colors: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = crate::i18n::t_resolved("Open", cx);
        let repeated = links.len() > 1;
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().mb_2().flex().flex_col().gap_1().child({
                let title = crate::i18n::t_resolved(heading, cx);
                controls::section_title(title.text).a11y_language(title.locale)
            }))
            .children(links.iter().map(|&(id, msgid)| {
                let title = crate::i18n::t_resolved(msgid, cx);
                let (name, name_locale) = if title.locale == open.locale {
                    (format!("{}, {}", title.text, open.text), open.locale)
                } else {
                    (format!("{msgid}, Open"), crate::i18n::SOURCE_LOCALE)
                };
                container(
                    title,
                    crate::i18n::locale_scope(
                        SharedString::from(format!("locale:page-link-{id}")),
                        open.locale,
                        (if repeated {
                            controls::text_button
                        } else {
                            controls::outline_button
                        })(
                            SharedString::from(format!("page-link-{id}")),
                            open.text,
                            true,
                            colors,
                            Some(Box::new(cx.listener(move |this, _, _, cx| {
                                this.select_page(super::navigation::page(id), cx)
                            }))),
                        )
                        .a11y_button(name)
                        .a11y_language(name_locale)
                        .debug_selector(move || format!("page-link-{id}")),
                    )
                    .into_any_element(),
                )
            }))
    }
}
