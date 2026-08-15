// File overview: Defines structured errors for capability discovery and semantic retrieval.

use std::error::Error;
use std::fmt;

use crate::local_ai::LocalModelProviderError;

pub type CapabilityDiscoveryResult<T> = Result<T, CapabilityDiscoveryError>;

#[derive(Debug)]
pub enum CapabilityDiscoveryError {
    Repository { message: String },
    Provider(LocalModelProviderError),
    InvalidProviderResponse { message: String },
    EmbeddingUnavailable { message: String },
    EmbeddingDimensionMismatch { expected: usize, actual: usize },
}

impl fmt::Display for CapabilityDiscoveryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Repository { message } => formatter.write_str(message),
            Self::Provider(error) => error.fmt(formatter),
            Self::InvalidProviderResponse { message } => formatter.write_str(message),
            Self::EmbeddingUnavailable { message } => formatter.write_str(message),
            Self::EmbeddingDimensionMismatch { expected, actual } => write!(
                formatter,
                "embedding dimension mismatch: expected {expected}, got {actual}"
            ),
        }
    }
}

impl Error for CapabilityDiscoveryError {}

impl From<rusqlite::Error> for CapabilityDiscoveryError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Repository {
            message: error.to_string(),
        }
    }
}

impl From<LocalModelProviderError> for CapabilityDiscoveryError {
    fn from(error: LocalModelProviderError) -> Self {
        Self::Provider(error)
    }
}
