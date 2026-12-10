// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use tempfile::{Builder, TempDir};

fn test_key() -> SigningKey {
    let mut seed = [0; 32];
    File::open("/dev/urandom")
        .unwrap()
        .read_exact(&mut seed)
        .unwrap();
    SigningKey::from_bytes(&seed)
}

fn record(key: &str, product: &str, vendor: &str, id: &str, strength: &str) -> Value {
    json!({"key":key,"product":product,"slot":"gps","status":"current",
    "positive_usb":{"vendor_id":vendor,"product_id":id},
    "negative_usb":{"vendor_id":"ffff","product_id":"ffff"},"strength":strength,
    "profile_revision":"1","profile":"USB GPS","notes":"Test fixture","instructions":"Observe only"})
}

struct Fixture {
    dir: TempDir,
    key: SigningKey,
    rows: Vec<Value>,
}
impl Fixture {
    fn new() -> Self {
        let dir = Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let f = Self {
            dir,
            key: test_key(),
            rows: vec![
                record(
                    "RBM-0003",
                    "VFAN UBX-G7020KT and VK-162",
                    "1546",
                    "01a7",
                    "identified",
                ),
                record(
                    "RBM-0008",
                    "Adafruit Ultimate GPS Breakout - 66 channel w/10 Hz updates - PA1616S",
                    "10c4",
                    "ea60",
                    "candidate",
                ),
            ],
        };
        f.publish();
        f
    }
    fn path(&self, name: &str) -> std::path::PathBuf {
        self.dir.path().join(name)
    }
    fn signed(&self, name: &str, data: &[u8]) {
        fs::write(self.path(name), data).unwrap();
        fs::write(
            self.path(&format!("{name}.sig")),
            self.key.sign(data).to_bytes(),
        )
        .unwrap();
    }
    fn index(&self) -> Value {
        serde_json::from_slice(&fs::read(self.path(INDEX)).unwrap()).unwrap()
    }
    fn publish(&self) {
        let mut members = Vec::new();
        for row in &self.rows {
            let bytes = serde_json::to_vec(row).unwrap();
            let key = row["key"].as_str().unwrap();
            self.signed(&format!("{key}.json"), &bytes);
            members.push(json!({"key":key,"sha256":hex::encode(Sha256::digest(bytes))}));
        }
        self.signed(
            INDEX,
            &serde_json::to_vec(&json!({"format":"brrd.catalogue.v1","models":members})).unwrap(),
        );
    }
    fn load(&self) -> Result<VerifiedCatalogue, String> {
        verify(self.dir.path(), &self.key.verifying_key())
    }
    fn refused(&self, reason: &str) {
        assert!(
            self.load().unwrap_err().contains(reason),
            "expected {reason}"
        );
    }
    fn wrong_key(&self) {
        let other = test_key();
        let raw = fs::read(self.path(INDEX)).unwrap();
        fs::write(self.path("catalogue.json.sig"), other.sign(&raw).to_bytes()).unwrap();
        self.refused("invalid signature for catalogue.json");
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        for file in fs::read_dir(self.dir.path()).unwrap() {
            fs::remove_file(file.unwrap().path()).unwrap();
        }
    }
}

#[test]
fn complete_catalogue() {
    let f = Fixture::new();
    let c = f.load().unwrap();
    assert_eq!(c.models().len(), 2);
    assert_eq!(
        c.digest(),
        hex::encode(Sha256::digest(fs::read(f.path(INDEX)).unwrap()))
    );
}
#[test]
fn unsigned() {
    let f = Fixture::new();
    fs::remove_file(f.path("catalogue.json.sig")).unwrap();
    f.refused("cannot open catalogue.json.sig");
}
#[test]
fn different_bytes_before_parsing() {
    let f = Fixture::new();
    fs::write(f.path(INDEX), b"{").unwrap();
    f.refused("invalid signature for catalogue.json");
}
#[test]
fn unrelated_key() {
    Fixture::new().wrong_key();
}
#[test]
fn release_feed_key_is_not_catalogue_authority() {
    Fixture::new().wrong_key();
}
#[test]
fn host_updater_key_is_not_catalogue_authority() {
    Fixture::new().wrong_key();
}
#[test]
fn truncated_signature() {
    let f = Fixture::new();
    fs::write(f.path("catalogue.json.sig"), [0; 63]).unwrap();
    f.refused("invalid signature length");
}
#[test]
fn altered_model() {
    let f = Fixture::new();
    fs::write(f.path("RBM-0003.json"), b"{}").unwrap();
    f.refused("digest mismatch");
}
#[test]
fn added_file() {
    let f = Fixture::new();
    fs::write(f.path("extra.json"), b"{}").unwrap();
    f.refused("unlisted file");
}
#[test]
fn missing_model() {
    let f = Fixture::new();
    fs::remove_file(f.path("RBM-0003.json")).unwrap();
    f.refused("cannot open RBM-0003.json");
}
#[test]
fn unsigned_model() {
    let f = Fixture::new();
    fs::remove_file(f.path("RBM-0003.json.sig")).unwrap();
    f.refused("cannot open RBM-0003.json.sig");
}
#[test]
fn swapped_model_signatures() {
    let f = Fixture::new();
    fs::copy(f.path("RBM-0008.json.sig"), f.path("RBM-0003.json.sig")).unwrap();
    f.refused("invalid signature for RBM-0003.json");
}
#[test]
fn model_symlink() {
    let f = Fixture::new();
    fs::remove_file(f.path("RBM-0003.json")).unwrap();
    std::os::unix::fs::symlink("RBM-0008.json", f.path("RBM-0003.json")).unwrap();
    f.refused("regular file");
}

#[test]
fn strict_signed_index() {
    let f = Fixture::new();
    let original = f.index();
    for (field, value, reason) in [
        ("key", "RBM-000g", "malformed RBM key"),
        ("key", "RBM-0003", "reused model key"),
        ("sha256", "bad", "invalid model digest"),
    ] {
        let mut index = original.clone();
        index["models"][1][field] = value.into();
        f.signed(INDEX, &serde_json::to_vec(&index).unwrap());
        f.refused(reason);
    }
    for (bytes, reason) in [
        (
            br#"{"format":"x","format":"y","models":[]}"#.as_slice(),
            "duplicate field",
        ),
        (
            br#"{"format":"x","unknown":1,"models":[]}"#,
            "unknown field",
        ),
        (br#"{"models":["#, "invalid catalogue JSON"),
    ] {
        f.signed(INDEX, bytes);
        f.refused(reason);
    }
}
#[test]
fn strict_signed_models() {
    let mut f = Fixture::new();
    let original = f.rows[0].clone();
    for (field, value, reason) in [
        ("product", "Other board", "issued key reused"),
        ("extra", "x", "unknown field"),
        ("slot", "wifi", "invalid slot"),
    ] {
        f.rows[0] = original.clone();
        f.rows[0][field] = value.into();
        f.publish();
        f.refused(reason);
    }
    f.rows[0] = original;
    f.rows[0]["positive_usb"]["serial"] = "not-a-match-input".into();
    f.publish();
    f.refused("unknown field");
    f.rows[0]["positive_usb"]
        .as_object_mut()
        .unwrap()
        .remove("serial");
    f.rows[1]["strength"] = "identified".into();
    f.publish();
    f.refused("shared bridge cannot identify");
}

#[test]
fn parser_properties() {
    let f = Fixture::new();
    for name in [INDEX, "RBM-0003.json", "RBM-0008.json"] {
        let bytes = fs::read(f.path(name)).unwrap();
        for end in 0..bytes.len() {
            let prefix = &bytes[..end];
            if name == INDEX {
                assert!(format::index(prefix).is_err());
            } else {
                assert!(format::model(prefix, &name[..8]).is_err());
            }
        }
    }
    // Reproducible arbitrary byte strings, including invalid UTF-8 and deep JSON.
    let mut seed = 0x7171u32;
    for n in 0..4096 {
        let bytes: Vec<_> = (0..n % 257)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect();
        let _ = format::index(&bytes);
        let _ = format::model(&bytes, "RBM-0003");
    }
    let deep = b"[".repeat(2048);
    assert!(format::index(&deep).is_err());
}

#[test]
fn supplied_key_signer_and_reviewed_models() {
    use std::process::Command;
    let temp = Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let root = temp.path();
    let pem = root.join("ephemeral.pem");
    let component = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(
        Command::new("openssl")
            .args(["genpkey", "-algorithm", "ED25519", "-out"])
            .arg(&pem)
            .status()
            .unwrap()
            .success()
    );
    let public = Command::new("openssl")
        .args(["pkey", "-in"])
        .arg(&pem)
        .args(["-pubout", "-outform", "DER"])
        .output()
        .unwrap();
    assert!(public.status.success());
    let key = VerifyingKey::from_bytes(public.stdout[12..].try_into().unwrap()).unwrap();
    let path = root.join("signed");
    let result = Command::new("python3")
        .arg(component.join("tools/sign-catalogue.py"))
        .arg(&pem)
        .arg(component.join("catalogue-src"))
        .arg(&path)
        .output()
        .unwrap();
    fs::remove_file(pem).unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let c = verify(&path, &key).unwrap();
    assert_eq!(c.models()[0].key, "RBM-0003");
    assert_eq!(c.models()[1].strength, Strength::Candidate);
    // Independent digest oracle over the exact bytes delivered by the signer.
    let digest = Command::new("sha256sum")
        .arg(path.join(INDEX))
        .output()
        .unwrap();
    assert!(digest.status.success());
    assert_eq!(
        String::from_utf8(digest.stdout)
            .unwrap()
            .split_whitespace()
            .next(),
        Some(c.digest())
    );
    for entry in fs::read_dir(&path).unwrap() {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
    fs::remove_dir(path).unwrap();
}
