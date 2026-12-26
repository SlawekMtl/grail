use std::sync::Arc;

use desktop_runtime::CancellationToken;
use gpui::{Context, Entity, EventEmitter, Global, ScrollHandle, Subscription, Window};

use crate::{
    contracts::ProductEvent,
    meeting::{claude_code, config::ProviderKind},
    product::{
        providers::ProviderView,
        services::{
            Action, Mutation, Operation, Outcome, ProductServices, Request, Scope, Surface,
        },
    },
};

mod sections;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Default)]
pub struct State {
    pub finishing: bool,
    pub finish_failed: bool,
    pub claude_installed: bool,
}

#[derive(Clone, Default)]
pub struct OnboardingPreview {
    pub state: State,
}

impl Global for OnboardingPreview {}

pub struct OnboardingView {
    services: Arc<dyn ProductServices>,
    transcription: Entity<ProviderView>,
    summaries: Entity<ProviderView>,
    state: State,
    live: bool,
    claude_installed: fn() -> bool,
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ProductEvent> for OnboardingView {}

impl OnboardingView {
    /// `transcription` and `summaries` are the settings pages' model pickers,
    /// whose downloads the product pane already runs.
    pub fn new(
        services: Arc<dyn ProductServices>,
        transcription: Entity<ProviderView>,
        summaries: Entity<ProviderView>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        for (view, kind) in [
            (&transcription, ProviderKind::Stt),
            (&summaries, ProviderKind::Llm),
        ] {
            view.update(cx, |view, cx| {
                view.select_kind(kind, cx);
                view.refresh(cx);
            });
        }
        let live = !cx.has_global::<OnboardingPreview>();
        let mut this = Self {
            _subscriptions: vec![
                cx.observe(&transcription, |_, _, cx| cx.notify()),
                cx.observe(&summaries, |_, _, cx| cx.notify()),
            ],
            services,
            transcription,
            summaries,
            state: State::default(),
            live,
            claude_installed: claude_code::installed,
            scroll: ScrollHandle::new(),
        };
        if live {
            this.check_claude(cx);
        } else {
            this.preview(cx);
            this._subscriptions
                .push(cx.observe_global::<OnboardingPreview>(|this, cx| this.preview(cx)));
        }
        this
    }

    fn preview(&mut self, cx: &mut Context<Self>) {
        self.state = cx.global::<OnboardingPreview>().state.clone();
        cx.notify();
    }

    fn check_claude(&mut self, cx: &mut Context<Self>) {
        self.state.claude_installed = (self.claude_installed)();
        cx.notify();
    }

    fn download(&mut self, model: String, cx: &mut Context<Self>) {
        if !self.live {
            return;
        }
        self.transcription
            .update(cx, |view, cx| view.pick(model, cx));
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        if !self.live || self.state.finishing {
            return;
        }
        self.state.finishing = true;
        self.state.finish_failed = false;
        let job = self.services.perform(
            Surface::Onboarding,
            Request {
                scope: Scope::default(),
                generation: 0,
                cancel: CancellationToken::new(),
            },
            Mutation {
                operation: Operation {
                    id: format!("onboarding-{:?}", Action::CompleteOnboarding).into(),
                    label: "".into(),
                    action: Action::CompleteOnboarding,
                    target_id: None,
                    disabled_reason: None,
                    confirmation: None,
                },
                fields: Default::default(),
            },
        );
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.state.finishing = false;
                match result {
                    Ok(Outcome::Refresh) => cx.emit(ProductEvent::NavigateWorkspace),
                    Err(error) => {
                        tracing::warn!(%error, "onboarding was not marked complete");
                        this.state.finish_failed = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
