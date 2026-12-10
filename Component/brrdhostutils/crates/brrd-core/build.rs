// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use sha2::{Digest, Sha256};
use std::{env, fs, io::ErrorKind, path::PathBuf, process::ExitCode};

// No key has been approved. Approval is independent of the bytes presented
// by a builder. An arbitrary generated key cannot label itself as a release key.
const APPROVED_SHA256: Option<&str> = None;

fn prepare() -> Result<(), String> {
    let trust = PathBuf::from("../../catalogue-trust");
    println!("cargo:rerun-if-changed={}", trust.display());
    let path = trust.join("ed25519.pub");
    let key = match fs::read_to_string(path) {
        Ok(text) => {
            let raw = hex::decode(text.trim()).map_err(|_| "invalid catalogue public key")?;
            if raw.len() != 32 {
                return Err("invalid catalogue public key length".into());
            }
            raw
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("cannot read catalogue public key: {e}")),
    };
    if env::var("PROFILE").as_deref() == Ok("release")
        || env::var_os("CARGO_FEATURE_CATALOGUE_RELEASE").is_some()
    {
        if key.is_empty() {
            return Err("release catalogue public key is absent".into());
        }
        let fingerprint = hex::encode(Sha256::digest(&key));
        if APPROVED_SHA256 != Some(fingerprint.as_str()) {
            return Err("catalogue key is not approved for release".into());
        }
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or("missing Cargo output directory")?);
    fs::write(out.join("catalogue.pub"), key).map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    match prepare() {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("{reason}");
            ExitCode::FAILURE
        }
    }
}
