//! E75 gateway error type. Library errors never echo credential values —
//! only lengths/positions (D9/D10 contract).

use crate::types::ErrorClass;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum GatewayError {
    #[error("policy denied destination (class=policy_denied, host_len={host_len})")]
    PolicyDenied { host_len: usize, why: &'static str },

    #[error("backend {backend} unavailable (class=infrastructure)")]
    Infrastructure { backend: String },

    #[error("backend {backend} does not support operation (class=unsupported)")]
    Unsupported { backend: String, operation: String },

    #[error("backend {backend} timed out (class=timeout)")]
    Timeout { backend: String },

    #[error("backend {backend} returned invalid response (class=invalid_response)")]
    InvalidResponse { backend: String },

    #[error("destination denied access (class=destination_denied, status={status:?})")]
    DestinationDenied { status: Option<u16> },

    #[error("destination rate limited (class=destination_rate_limited)")]
    DestinationRateLimited,

    #[error("unauthorized (class=unauthorized)")]
    Unauthorized,

    #[error("global deadline exceeded (class=deadline_exceeded)")]
    DeadlineExceeded,

    #[error("gateway overloaded (class=overloaded)")]
    Overloaded,

    #[error("bad request: {0}")]
    BadRequest(String),

    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

impl GatewayError {
    pub fn class(&self) -> ErrorClass {
        match self {
            GatewayError::PolicyDenied { .. } => ErrorClass::PolicyDenied,
            GatewayError::Infrastructure { .. } => ErrorClass::Infrastructure,
            GatewayError::Unsupported { .. } => ErrorClass::Unsupported,
            GatewayError::Timeout { .. } => ErrorClass::Timeout,
            GatewayError::InvalidResponse { .. } => ErrorClass::InvalidResponse,
            GatewayError::DestinationDenied { .. } => ErrorClass::DestinationDenied,
            GatewayError::DestinationRateLimited => ErrorClass::DestinationRateLimited,
            GatewayError::Unauthorized => ErrorClass::Unauthorized,
            GatewayError::DeadlineExceeded => ErrorClass::DeadlineExceeded,
            GatewayError::Overloaded => ErrorClass::Overloaded,
            GatewayError::BadRequest(_) => ErrorClass::PolicyDenied,
            GatewayError::Io(_) => ErrorClass::Infrastructure,
        }
    }
}
