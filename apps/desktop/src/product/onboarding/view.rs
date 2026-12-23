use std::sync::Arc;

use desktop_runtime::CancellationToken;
use gpui::{Context, EventEmitter, Global, ScrollHandle, Subscription, Window};

use super::bgm::Bgm;
use crate::{
    contracts::ProductEvent,
    product::services::{
        Action, Mutation, Operation, Outcome, ProductServices, Request, Scope, Surface,
    },
};

mod sections;

#[derive(Clone, Debug, Default)]
pub struct State {
    pub finishing: bool,
    pub finish_failed: bool,
    pub muted: bool,
}

#[derive(Clone, Default)]
pub struct OnboardingPreview {
    pub state: State,
}

impl Global for OnboardingPreview {}

pub struct OnboardingView {
    services: Arc<dyn ProductServices>,
    state: State,
    live: bool,
    bgm: Option<Bgm>,
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ProductEvent> for OnboardingView {}

impl OnboardingView {
    pub fn new(
        services: Arc<dyn ProductServices>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let live = !cx.has_global::<OnboardingPreview>();
        let mut this = Self {
            services,
            state: State::default(),
            live,
            bgm: None,
            scroll: ScrollHandle::new(),
            _subscriptions: Vec::new(),
        };
        if live {
            this.bgm = Some(Bgm::play());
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

    fn set_muted(&mut self, cx: &mut Context<Self>) {
        self.state.muted = !self.state.muted;
        if let Some(bgm) = &self.bgm {
            bgm.set_muted(self.state.muted);
        }
        cx.notify();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        if !self.live || self.state.finishing {
            return;
        }
        self.state.finishing = true;
        self.state.finish_failed = false;
        self.bgm = None;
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
                    Ok(Outcome::OpenSession(session)) => {
                        cx.emit(ProductEvent::OpenSession(session))
                    }
                    _ => this.state.finish_failed = true,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
