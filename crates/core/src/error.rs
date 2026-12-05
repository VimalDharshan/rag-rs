/// Errors raised by the core crate itself (configuration and telemetry setup).
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("invalid configuration: {0}")]
    Config(Box<figment::Error>),
    #[error("tracing setup failed: {0}")]
    Telemetry(String),
}

impl From<figment::Error> for CoreError {
    fn from(err: figment::Error) -> Self {
        Self::Config(Box::new(err))
    }
}
