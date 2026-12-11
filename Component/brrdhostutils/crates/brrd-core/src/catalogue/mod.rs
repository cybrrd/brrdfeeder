// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! A complete authenticated snapshot of the host package's model catalogue.
mod format;
mod matching;
use ed25519_dalek::{Signature, VerifyingKey};
pub use format::{Model, Status, Strength, UsbRule};
pub use matching::{Attachment, Match};
use rustix::fs::{Mode, OFlags, open, openat};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::Read,
    os::fd::AsRawFd,
    path::Path,
};

pub const INSTALLED_DIR: &str = "/usr/share/brrdhostutils/catalogue";
const PUBLIC_KEY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/catalogue.pub"));
const JSON_LIMIT: usize = 64 * 1024;
const INDEX: &str = "catalogue.json";

#[derive(Debug)]
pub struct VerifiedCatalogue {
    digest: String,
    models: Vec<Model>,
}

impl VerifiedCatalogue {
    pub fn digest(&self) -> &str {
        &self.digest
    }
    pub fn models(&self) -> &[Model] {
        &self.models
    }

    /// Read installed or staged catalogue files with the build's dedicated key.
    pub fn load(path: &Path) -> Result<Self, String> {
        let raw: &[u8; 32] = PUBLIC_KEY
            .try_into()
            .map_err(|_| "catalogue public key is absent")?;
        let key = VerifyingKey::from_bytes(raw).map_err(|_| "invalid catalogue public key")?;
        verify(path, &key)
    }
}

fn read_file(dir: &File, name: &str, limit: usize) -> Result<Vec<u8>, String> {
    // Resolve once without entering a device driver or waiting on a FIFO.
    let fd = openat(
        dir,
        name,
        OFlags::PATH | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .map_err(|e| format!("cannot open {name}: {e}"))?;
    let pinned = File::from(fd);
    if !pinned
        .metadata()
        .map_err(|_| format!("cannot inspect {name}"))?
        .is_file()
    {
        return Err(format!("{name} must be a regular file"));
    }
    let mut bytes = Vec::new();
    File::open(format!("/proc/self/fd/{}", pinned.as_raw_fd()))
        .and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| format!("cannot read {name}"))?;
    if bytes.len() > limit {
        return Err(format!("{name} exceeds its length limit"));
    }
    Ok(bytes)
}

fn authenticate(dir: &File, name: &str, bytes: &[u8], key: &VerifyingKey) -> Result<(), String> {
    let raw = read_file(dir, &format!("{name}.sig"), 64)?;
    let sig =
        Signature::from_slice(&raw).map_err(|_| format!("invalid signature length for {name}"))?;
    key.verify_strict(bytes, &sig)
        .map_err(|_| format!("invalid signature for {name}"))
}

fn verify(path: &Path, key: &VerifyingKey) -> Result<VerifiedCatalogue, String> {
    if key.is_weak() {
        return Err("invalid catalogue public key".into());
    }
    let dir = File::from(
        open(
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| "cannot open catalogue directory")?,
    );
    let raw = read_file(&dir, INDEX, JSON_LIMIT)?;
    authenticate(&dir, INDEX, &raw, key)?;
    let index = format::index(&raw)?;
    let digest = hex::encode(Sha256::digest(&raw));
    let mut expected = BTreeSet::from([INDEX.to_owned(), format!("{INDEX}.sig")]);
    let mut models = Vec::new();
    for member in index.models {
        let name = format!("{}.json", member.key);
        let bytes = read_file(&dir, &name, JSON_LIMIT)?;
        if hex::encode(Sha256::digest(&bytes)) != member.sha256 {
            return Err(format!("digest mismatch for {name}"));
        }
        authenticate(&dir, &name, &bytes, key)?;
        models.push(format::model(&bytes, &member.key)?);
        expected.insert(format!("{name}.sig"));
        expected.insert(name);
    }
    for entry in fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))
        .map_err(|_| "cannot list catalogue")?
    {
        let name = entry
            .map_err(|_| "cannot list catalogue entry")?
            .file_name();
        if !name.to_str().is_some_and(|s| expected.remove(s)) {
            return Err("unlisted file in catalogue".into());
        }
    }
    if !expected.is_empty() {
        return Err("catalogue file disappeared".into());
    }
    models.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(VerifiedCatalogue { digest, models })
}

#[cfg(test)]
mod tests;
