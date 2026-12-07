//! `aps-verify`: the local payment decision record verifier.
//!
//! ```text
//! aps-verify verify --record <path|-> [--public-key <hex>]... [--pretty]
//! aps-verify public-key --seed <hex>
//!
//! Exit codes:
//!   0  valid_signature_consistent
//!   1  any other overall status (invalid, unverified, unsigned, inconsistent)
//!   2  usage error
//! ```
//!
//! `public-key` derives the `ed25519:<hex>` key a verifier trusts from a
//! 32-byte hex seed. The seed is used in memory and never written; passing a
//! real seed on a command line leaves it in shell history, so prefer the
//! `APS_DECISION_SIGNING_KEY` variable at signing time and keep the seed
//! offline.

use std::process::ExitCode;

use serde_json::json;

use aps_decision::{verify_record_bytes, DecisionSigner, TrustedKey};

const USAGE: &str = "usage:
  aps-verify verify --record <path|-> [--public-key <hex>]... [--pretty]
  aps-verify public-key --seed <hex>";

enum Command {
    Verify {
        record: String,
        public_keys: Vec<String>,
        pretty: bool,
    },
    PublicKey {
        seed: String,
    },
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match parse(args) {
        Ok(Command::Verify {
            record,
            public_keys,
            pretty,
        }) => run_verify(&record, &public_keys, pretty),
        Ok(Command::PublicKey { seed }) => run_public_key(&seed),
        Err(message) => {
            eprintln!("aps-verify: {message}");
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn parse(args: Vec<String>) -> Result<Command, String> {
    let mut args = args.into_iter().peekable();
    let head = args.peek().cloned();
    let (mut record, mut public_keys, mut pretty) = (None, Vec::<String>::new(), false);
    let mut seed = None;
    let mut command = head.as_deref().unwrap_or("");
    if matches!(command, "verify" | "public-key") {
        args.next();
    } else {
        command = "verify";
    }
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--record" => {
                if record.is_some() {
                    return Err("--record was supplied twice".to_string());
                }
                record = Some(args.next().ok_or("--record needs a path")?);
            }
            "--public-key" => {
                public_keys.push(args.next().ok_or("--public-key needs a hex value")?);
            }
            "--seed" => {
                if seed.is_some() {
                    return Err("--seed was supplied twice".to_string());
                }
                seed = Some(args.next().ok_or("--seed needs a hex value")?);
            }
            "--pretty" => pretty = true,
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    match command {
        "verify" => {
            let record = record.ok_or("verify needs --record <path|->")?;
            Ok(Command::Verify {
                record,
                public_keys,
                pretty,
            })
        }
        "public-key" => {
            if record.is_some() || pretty || !public_keys.is_empty() {
                return Err("public-key takes only --seed".to_string());
            }
            Ok(Command::PublicKey {
                seed: seed.ok_or("public-key needs --seed <hex>")?,
            })
        }
        other => Err(format!("unknown command {other:?}")),
    }
}

fn run_verify(path: &str, public_keys: &[String], pretty: bool) -> ExitCode {
    let raw = match read_record(path) {
        Ok(raw) => raw,
        Err(message) => {
            eprintln!("aps-verify: {message}");
            return ExitCode::from(2);
        }
    };
    let mut trusted = Vec::new();
    for text in public_keys {
        match TrustedKey::ed25519_hex(text) {
            Ok(key) => trusted.push(key),
            Err(message) => {
                eprintln!("aps-verify: {message}");
                return ExitCode::from(2);
            }
        }
    }
    let report = verify_record_bytes(&raw, &trusted);
    let rendered = if pretty {
        serde_json::to_string_pretty(&report)
    } else {
        serde_json::to_string(&report)
    };
    match rendered {
        Ok(text) => println!("{text}"),
        Err(err) => {
            eprintln!("aps-verify: cannot render the report: {err}");
            return ExitCode::from(1);
        }
    }
    if report.overall == "valid_signature_consistent" {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn run_public_key(seed: &str) -> ExitCode {
    let signer = match DecisionSigner::from_seed_hex(seed) {
        Ok(signer) => signer,
        Err(err) => {
            eprintln!("aps-verify: {err}");
            return ExitCode::from(2);
        }
    };
    println!(
        "{}",
        json!({
            "algorithm": "ed25519",
            "public_key_hex": signer.public_key_hex(),
            "key_id": signer.key_id(),
        })
    );
    ExitCode::SUCCESS
}

fn read_record(path: &str) -> Result<Vec<u8>, String> {
    if path == "-" {
        use std::io::Read as _;
        let mut raw = Vec::new();
        std::io::stdin()
            .read_to_end(&mut raw)
            .map_err(|err| format!("cannot read stdin: {err}"))?;
        return Ok(raw);
    }
    std::fs::read(path).map_err(|err| format!("cannot read {path}: {err}"))
}
