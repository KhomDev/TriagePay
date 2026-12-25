// Each integration-test crate uses a different subset of these helpers.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

use serde_json::{json, Value};

pub type Handler = Arc<dyn Fn(&Value) -> Result<Value, Value> + Send + Sync>;

pub struct StubRpc {
    pub url: String,
    requests: Arc<Mutex<Vec<Value>>>,
}

impl StubRpc {
    pub fn start(handler: Handler) -> StubRpc {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().expect("local addr").port();
        let requests: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&requests);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let recorded = Arc::clone(&recorded);
                let handler = Arc::clone(&handler);
                thread::spawn(move || handle_one(stream, handler, recorded));
            }
        });
        StubRpc {
            url: format!("http://127.0.0.1:{port}"),
            requests,
        }
    }

    pub fn requests(&self) -> Vec<Value> {
        self.requests.lock().map(|r| r.clone()).unwrap_or_default()
    }
}

fn handle_one(mut stream: TcpStream, handler: Handler, recorded: Arc<Mutex<Vec<Value>>>) {
    let mut buffer: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buffer.extend_from_slice(&chunk[..n]);
                if let Some(header_end) = find_header_end(&buffer) {
                    let header = String::from_utf8_lossy(&buffer[..header_end]).to_string();
                    let content_length = header
                        .lines()
                        .find_map(|line| {
                            let lower = line.to_ascii_lowercase();
                            if lower.starts_with("content-length:") {
                                line.split(':')
                                    .nth(1)
                                    .and_then(|v| v.trim().parse::<usize>().ok())
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);
                    if buffer.len() >= header_end + 4 + content_length {
                        break;
                    }
                }
            }
            Err(_) => break,
        }
    }
    let body = String::from_utf8_lossy(&buffer).to_string();
    let json_body = body.split("\r\n\r\n").nth(1).unwrap_or_default();
    let request: Value = match serde_json::from_str(json_body) {
        Ok(value) => value,
        Err(_) => return,
    };
    if let Ok(mut recorded) = recorded.lock() {
        recorded.push(request.clone());
    }
    let response = match handler(&request) {
        Ok(result) => json!({"jsonrpc": "2.0", "id": "aps-near", "result": result}),
        Err(error) => json!({"jsonrpc": "2.0", "id": "aps-near", "error": error}),
    };
    let text = response.to_string();
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        text.len(),
        text
    );
    let _ = stream.flush();
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

pub fn tx_not_found_error() -> Value {
    json!({
        "code": -32000,
        "message": "Server error",
        "data": "Tx 6zgh2u9DqHHiXzdy9ouTP7oGky2T4nugbhqsK7wQHnZS not found"
    })
}

pub fn method_not_found_error(method: &str) -> Value {
    json!({
        "name": "REQUEST_VALIDATION_ERROR",
        "cause": { "name": "METHOD_NOT_FOUND", "info": { "method_name": method } },
        "code": -32601,
        "message": "Method not found",
        "data": method
    })
}

pub fn timeout_error() -> Value {
    json!({
        "name": "HANDLER_ERROR",
        "cause": { "info": { "cause": "NOT_OBSERVED" }, "name": "TIMEOUT_ERROR" },
        "code": -32000,
        "message": "Server error",
        "data": "Timeout"
    })
}

pub fn is_tx_status_method(method: &str) -> bool {
    matches!(method, "tx_status" | "EXPERIMENTAL_tx_status" | "tx")
}

#[allow(clippy::too_many_arguments)]
pub fn successful_ft_transfer_tx(
    tx_hash: &str,
    signer: &str,
    asset_contract: &str,
    gateway: &str,
    memo: &str,
    amount_atomic: &str,
    deposit_yocto: &str,
) -> Value {
    let args = json!({
        "receiver_id": gateway,
        "amount": amount_atomic,
        "memo": memo,
    });
    let action = json!({ "FunctionCall": {
        "method_name": "ft_transfer",
        "args": b64_encode(args.to_string().as_bytes()),
        "gas": 30000000000000u64,
        "deposit": deposit_yocto
    } });
    transfer_outcome(
        tx_hash,
        signer,
        asset_contract,
        vec![action],
        json!({ "SuccessValue": "" }),
        vec![nep141_event(signer, gateway, amount_atomic, memo)],
    )
}

pub fn nep141_event(old_owner: &str, new_owner: &str, amount: &str, memo: &str) -> String {
    let event = json!({
        "standard": "nep141",
        "version": "1.0.0",
        "event": "ft_transfer",
        "data": [{
            "old_owner_id": old_owner,
            "new_owner_id": new_owner,
            "amount": amount,
            "memo": memo
        }]
    });
    format!("EVENT_JSON:{event}")
}

pub fn transfer_outcome(
    tx_hash: &str,
    signer: &str,
    receiver: &str,
    actions: Vec<Value>,
    receipt_status: Value,
    logs: Vec<String>,
) -> Value {
    let receipt = format!("{tx_hash}-r1");
    let top = if receipt_status.get("Failure").is_some() {
        receipt_status.clone()
    } else {
        json!({ "SuccessValue": "" })
    };
    json!({
        "final_execution_status": "FINAL",
        "status": top,
        "transaction": {
            "signer_id": signer,
            "receiver_id": receiver,
            "actions": actions.clone(),
            "nonce": 7,
            "hash": tx_hash
        },
        "transaction_outcome": {
            "id": tx_hash,
            "block_hash": "blockhash",
            "outcome": {
                "executor_id": signer,
                "receipt_ids": [receipt.clone()],
                "status": { "SuccessReceiptId": receipt.clone() },
                "logs": []
            }
        },
        "receipts_outcome": [{
            "id": receipt.clone(),
            "outcome": {
                "executor_id": receiver,
                "status": receipt_status,
                "logs": logs,
                "receipt_ids": []
            }
        }],
        "receipts": [{
            "receipt_id": receipt,
            "predecessor_id": signer,
            "receiver_id": receiver,
            "receipt": { "Action": { "actions": actions, "signer_id": signer } }
        }]
    })
}

pub fn failed_tx(tx_hash: &str, signer: &str, receiver: &str) -> Value {
    transfer_outcome(
        tx_hash,
        signer,
        receiver,
        vec![json!({ "CreateAccount": {} })],
        json!({ "Failure": { "ActionError": { "index": 0, "kind": "function_call_error" } } }),
        Vec::new(),
    )
}

pub fn fixture_result(raw: &str, memo: Option<&str>) -> Value {
    let text = match memo {
        Some(memo) => raw.replace("aps2_fixture_00001", memo),
        None => raw.to_string(),
    };
    let doc: Value = serde_json::from_str(&text).expect("fixture is JSON");
    doc["response"]["result"].clone()
}

fn b64_encode(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
