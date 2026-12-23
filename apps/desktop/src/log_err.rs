#[macro_export]
macro_rules! log_err {
    ($result:expr $(,)?) => {
        match $result {
            Ok(value) => Some(value),
            Err(error) => {
                ::tracing::error!(%error);
                None
            }
        }
    };
}
