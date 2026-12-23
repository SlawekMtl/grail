use crate::meeting::capture::Phase;

#[derive(Default)]
pub struct DockIndicator {
    shown: bool,
}

impl DockIndicator {
    pub fn sync(&mut self, phase: Phase) {
        let Some(show) = self.change(phase) else {
            return;
        };
        let _ = show;
    }

    fn change(&mut self, phase: Phase) -> Option<bool> {
        let show = matches!(phase, Phase::Listening | Phase::Finalizing);
        (self.shown != show).then(|| {
            self.shown = show;
            show
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_badge_shows_from_capture_start_until_capture_stops() {
        let mut dock = DockIndicator::default();
        let changes: Vec<_> = [
            Phase::Idle,
            Phase::Loading,
            Phase::Listening,
            Phase::Listening,
            Phase::Finalizing,
            Phase::Idle,
            Phase::Loading,
            Phase::Failed,
        ]
        .into_iter()
        .map(|phase| dock.change(phase))
        .collect();
        assert_eq!(
            changes,
            [None, None, Some(true), None, None, Some(false), None, None]
        );
    }
}
