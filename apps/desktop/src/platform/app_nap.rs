pub struct Guard {}

impl Guard {
    pub fn begin(reason: &str) -> Self {
        let _ = reason;
        Self {}
    }
}
