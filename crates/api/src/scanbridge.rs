use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

#[derive(Debug, Clone)]
pub struct ScanLauncher {
    python: String,
    scanner_dir: PathBuf,
    timeout: Duration,
    sku: &'static str,
}

pub const SCANNER_SKUS: [&str; 2] = [aps_core::SCAN_SKU, aps_core::TRIAGE_V2_SKU];

pub fn sku_from_env() -> Option<&'static str> {
    match std::env::var("APS_SCAN_SKU") {
        Err(_) => Some(aps_core::SCAN_SKU),
        Ok(raw) if raw.trim().is_empty() => Some(aps_core::SCAN_SKU),
        Ok(raw) => SCANNER_SKUS.iter().copied().find(|sku| *sku == raw.trim()),
    }
}

impl ScanLauncher {
    pub fn new(python: impl Into<String>, scanner_dir: PathBuf, timeout: Duration) -> Self {
        ScanLauncher {
            python: python.into(),
            scanner_dir,
            timeout,
            sku: aps_core::SCAN_SKU,
        }
    }

    pub fn with_sku(mut self, sku: &'static str) -> Self {
        self.sku = sku;
        self
    }

    pub fn sku(&self) -> &'static str {
        self.sku
    }

    pub fn discover() -> Self {
        let python = std::env::var("APS_SCANNER_PYTHON").unwrap_or_else(|_| default_python());
        let scanner_dir = std::env::var("APS_SCANNER_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| default_scanner_dir());
        let timeout = Duration::from_secs(
            std::env::var("APS_SCANNER_TIMEOUT_SECS")
                .ok()
                .and_then(|raw| raw.trim().parse::<u64>().ok())
                .unwrap_or(30),
        );
        ScanLauncher {
            python,
            scanner_dir,
            timeout,
            sku: sku_from_env().unwrap_or(aps_core::SCAN_SKU),
        }
    }

    pub async fn launch(&self, envelope_json: &str) -> Result<ScanOutcome, ScanBridgeError> {
        let mut command = Command::new(&self.python);
        command
            .arg("-m")
            .arg("aps_scanner")
            .arg("--sku")
            .arg(self.sku)
            .current_dir(&self.scanner_dir);
        // The scanner runs in its own directory, so a relative path in one
        // of these variables would resolve against the wrong folder and the
        // judge would fail closed without saying why. Resolve them against
        // this process's working directory first.
        for (name, path) in relative_path_overrides() {
            command.env(name, path);
        }
        // The model judge must give up before this process is killed, so
        // a slow Stage B call fails closed (needs_evidence) and the scan
        // still produces a report. Five seconds cover start-up and Stage A.
        command.env(STAGE_B_BUDGET_ENV, stage_b_budget(self.timeout).to_string());
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // A timed-out scanner is killed when its future is dropped.
            .kill_on_drop(true)
            .spawn()
            .map_err(|err| ScanBridgeError::Launch(format!("cannot start scanner: {err}")))?;
        {
            let mut stdin = child
                .stdin
                .take()
                .ok_or_else(|| ScanBridgeError::Launch("scanner stdin unavailable".to_string()))?;
            stdin
                .write_all(envelope_json.as_bytes())
                .await
                .map_err(|err| {
                    ScanBridgeError::Launch(format!("cannot write scanner stdin: {err}"))
                })?;
            // stdin drops here: the scanner sees EOF and answers.
        }
        let output = match tokio::time::timeout(self.timeout, child.wait_with_output()).await {
            Err(_) => {
                return Err(ScanBridgeError::Timeout {
                    seconds: self.timeout.as_secs(),
                })
            }
            Ok(result) => result,
        }
        .map_err(|err| ScanBridgeError::Launch(format!("scanner did not run: {err}")))?;
        parse_output(output.status, &output.stdout, &output.stderr)
    }
}

pub const STAGE_B_BUDGET_ENV: &str = "APS_TRIAGE_BUDGET_SECS";

pub fn stage_b_budget(timeout: Duration) -> u64 {
    timeout.as_secs().saturating_sub(5).max(1)
}

pub const PATH_VARIABLES: [&str; 3] = [
    "APS_TRIAGE_CASSETTES",
    "APS_TRIAGE_CACHE_DIR",
    "APS_TRIAGE_MODEL_DIR",
];

pub fn relative_path_overrides() -> Vec<(&'static str, PathBuf)> {
    let Ok(cwd) = std::env::current_dir() else {
        return Vec::new();
    };
    PATH_VARIABLES
        .iter()
        .filter_map(|name| {
            let value = std::env::var(name).ok()?;
            let value = value.trim();
            if value.is_empty() {
                return None;
            }
            let path = PathBuf::from(value);
            (!path.is_absolute()).then(|| (*name, cwd.join(path)))
        })
        .collect()
}

fn default_python() -> String {
    for candidate in ["python3", "python"] {
        let probe = std::process::Command::new(candidate)
            .arg("--version")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .output();
        if let Ok(out) = probe {
            if out.status.success() {
                return candidate.to_string();
            }
        }
    }
    "python3".to_string()
}

fn default_scanner_dir() -> PathBuf {
    let candidates = ["scanner", "../scanner", "../../scanner", "../../../scanner"];
    for candidate in candidates {
        let path = PathBuf::from(candidate);
        if path.join("aps_scanner").join("__main__.py").exists() {
            return path;
        }
    }
    PathBuf::from("scanner")
}

fn parse_output(
    status: std::process::ExitStatus,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<ScanOutcome, ScanBridgeError> {
    let code = status.code();
    let stdout_text = String::from_utf8_lossy(stdout);
    match code {
        Some(0) => {
            let report: Value = serde_json::from_str(&stdout_text).map_err(|err| {
                ScanBridgeError::MalformedOutput(format!("scanner stdout is not JSON: {err}"))
            })?;
            let hash = report
                .get("content_hash")
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| {
                    ScanBridgeError::MalformedOutput("report is missing content_hash".to_string())
                })?;
            if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(ScanBridgeError::MalformedOutput(
                    "content_hash must be 64 hex characters".to_string(),
                ));
            }
            Ok(ScanOutcome::Report {
                report,
                content_hash: hash.to_string(),
            })
        }
        Some(2) => {
            let payload: Value = serde_json::from_str(&stdout_text).map_err(|err| {
                ScanBridgeError::MalformedOutput(format!("scanner error output is not JSON: {err}"))
            })?;
            let errors = payload
                .get("errors")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            Ok(ScanOutcome::InvalidInput { errors })
        }
        other => Err(ScanBridgeError::ScannerFailed {
            exit_code: other,
            stderr: String::from_utf8_lossy(stderr).trim().to_string(),
        }),
    }
}

#[derive(Debug)]
pub enum ScanOutcome {
    Report { report: Value, content_hash: String },
    InvalidInput { errors: Vec<String> },
}

#[derive(Debug)]
pub enum ScanBridgeError {
    Launch(String),
    Timeout {
        seconds: u64,
    },
    MalformedOutput(String),
    ScannerFailed {
        exit_code: Option<i32>,
        stderr: String,
    },
}
