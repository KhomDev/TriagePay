use aps_core::CoreError;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    pub(crate) fn validation(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "validation_error", message)
    }

    pub(crate) fn unknown_account(account: &str) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "unknown_account",
            format!("unknown account: {account}"),
        )
    }

    pub(crate) fn unknown_job(job: &str) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "unknown_job",
            format!("unknown job: {job}"),
        )
    }

    pub(crate) fn unknown_intent(intent: &str) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "unknown_intent",
            format!("unknown payment intent: {intent}"),
        )
    }

    pub(crate) fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, code, message)
    }

    pub(crate) fn service_unavailable(message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "provider_unavailable",
            message,
        )
    }

    pub(crate) fn dev_only_route() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "dev_only_route",
            "this route exists only with the mock payment provider",
        )
    }

    pub(crate) fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, code, message)
    }

    pub(crate) fn insufficient_funds(message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "insufficient_funds",
            message,
        )
    }

    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", message)
    }
}

impl From<CoreError> for ApiError {
    fn from(err: CoreError) -> Self {
        match err {
            CoreError::Validation(_) => Self::validation(err.to_string()),
            CoreError::UnknownAccount(account) => Self::unknown_account(&account),
            CoreError::UnknownJob(job) => Self::unknown_job(&job),
            CoreError::IdempotencyConflict(_) => {
                Self::conflict("idempotency_conflict", err.to_string())
            }
            CoreError::IllegalTransition { .. } => {
                Self::conflict("illegal_transition", err.to_string())
            }
            CoreError::InsufficientFunds { .. } => Self::insufficient_funds(err.to_string()),
            CoreError::Overflow => Self::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "overflow",
                err.to_string(),
            ),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = Json(json!({
            "error": { "code": self.code, "message": self.message }
        }));
        (self.status, body).into_response()
    }
}
