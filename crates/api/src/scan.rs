use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::json;

use aps_core::{JobState, ReportHash};

use crate::dto::SettlementJson;
use crate::error::ApiError;
use crate::handlers::known_job;
use crate::scanbridge::{ScanBridgeError, ScanOutcome};
use crate::AppState;

pub async fn scan_job(
    State(state): State<AppState>,
    Path(job_id): Path<String>,
    body: Bytes,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let raw = std::str::from_utf8(&body)
        .map_err(|_| ApiError::validation("request body must be UTF-8 JSON"))?;
    let probe: serde_json::Value = serde_json::from_str(raw)
        .map_err(|_| ApiError::validation("request body must be valid JSON"))?;
    if !probe.is_object() {
        return Err(ApiError::validation("request body must be a JSON object"));
    }

    let job = known_job(&state, &job_id)?;
    {
        let ledger = state.read_ledger().await;
        match ledger.job_state(&job) {
            Err(err) => return Err(ApiError::from(err)),
            Ok(JobState::Running) => {}
            Ok(other) => {
                return Err(ApiError::conflict(
                    "illegal_transition",
                    format!("scan requires the job to be running, but it is {other}"),
                ))
            }
        }
    }

    let outcome = match state.scan_launcher().launch(raw).await {
        Ok(outcome) => outcome,
        Err(err @ ScanBridgeError::Timeout { .. }) => {
            // A hard timeout is terminal: the job is refunded at once, so a
            // retry loop cannot re-bill a model call per attempt while it
            // holds a scanner process.
            let message = bridge_failure_message(&err);
            let mut ledger = state.write_ledger().await;
            ledger.refund(&job, "scanner timed out")?;
            return Err(ApiError::internal(format!(
                "{message}; the job was refunded - reserve again to retry"
            )));
        }
        Err(err) => return Err(bridge_error(err)),
    };
    let (report, content_hash) = match outcome {
        ScanOutcome::Report {
            report,
            content_hash,
        } => (report, content_hash),
        ScanOutcome::InvalidInput { errors } => {
            // Bound every message and the joined total: scanner errors are
            // trusted only up to their fixed vocabulary, and a hostile
            // payload must never be reflected into an HTTP body.
            let joined = if errors.is_empty() {
                "the envelope failed validation".to_string()
            } else {
                errors
                    .iter()
                    .map(|error| truncate_at_char_boundary(error, 120))
                    .collect::<Vec<_>>()
                    .join("; ")
            };
            let joined = truncate_at_char_boundary(&joined, 500);
            return Err(ApiError::validation(format!(
                "envelope failed validation: {joined}"
            )));
        }
    };

    let hash = ReportHash::from_hex(&content_hash)
        .map_err(|_| ApiError::internal("scanner produced an invalid report hash"))?;
    let settlement = {
        let mut ledger = state.write_ledger().await;
        ledger.settle(&job, hash)?
    };
    let status = if settlement.replayed {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((
        status,
        Json(json!({
            "settlement": SettlementJson::from(settlement),
            "report": report,
        })),
    ))
}

fn truncate_at_char_boundary(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub(crate) fn bridge_failure_message(err: &ScanBridgeError) -> String {
    match err {
        ScanBridgeError::Launch(detail) => {
            eprintln!(
                "aps-api: scanner launch failed ({} bytes of detail withheld)",
                detail.len()
            );
            "the scanner could not start".to_string()
        }
        ScanBridgeError::Timeout { seconds } => {
            format!("the scanner timed out after {seconds}s")
        }
        ScanBridgeError::MalformedOutput(detail) => {
            eprintln!(
                "aps-api: scanner output malformed ({} bytes of detail withheld)",
                detail.len()
            );
            "the scanner produced malformed output".to_string()
        }
        ScanBridgeError::ScannerFailed { exit_code, stderr } => {
            eprintln!(
                "aps-api: scanner exited with {exit_code:?} ({} bytes of stderr withheld)",
                stderr.len()
            );
            "the scanner failed".to_string()
        }
    }
}

fn bridge_error(err: ScanBridgeError) -> ApiError {
    ApiError::internal(format!(
        "{}; the reservation is refundable",
        bridge_failure_message(&err)
    ))
}
