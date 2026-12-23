use gpui::{Context, Div, Entity, div, prelude::*};

use super::ProductPane;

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
        self.profile = Some((card.clone(), observer));
        card
    }

    pub(super) fn hub_page(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        (self.active.id == "profile").then(|| body().child(self.profile(cx)))
    }
}
