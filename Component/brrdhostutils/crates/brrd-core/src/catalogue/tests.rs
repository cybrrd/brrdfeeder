// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use tempfile::Builder;

fn test_key() -> SigningKey {
    let mut seed = [0; 32];
    File::open("/dev/urandom")
        .unwrap()
        .read_exact(&mut seed)
        .unwrap();
    SigningKey::from_bytes(&seed)
}

fn record(key: &str, product: &str, vendor: &str, id: &str, strength: &str) -> Value {
    let hardware = if key == "RBM-0003" {
        "u-blox 7"
    } else {
        "MediaTek MTK3339"
    };
    json!({"key":key,"product":product,"hardware":hardware,"slot":"gps","status":"current",
    "positive_usb":{"vendor_id":vendor,"product_id":id},
    "negative_usb":{"vendor_id":"ffff","product_id":"ffff"},"strength":strength,
    "profile_revision":"1","profile":"USB GPS","notes":"Test fixture","instructions":"Observe only"})
}

// Own the test files explicitly, including on assertion failure.
struct Scratch(std::path::PathBuf);
impl Scratch {
    fn new() -> Self {
        Self(
            Builder::new()
                .permissions(fs::Permissions::from_mode(0o700))
                .tempdir()
                .unwrap()
                .keep(),
        )
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        for entry in fs::read_dir(&self.0).unwrap().map(Result::unwrap) {
            if entry.file_type().unwrap().is_dir() {
                for file in fs::read_dir(entry.path()).unwrap() {
                    fs::remove_file(file.unwrap().path()).unwrap();
                }
                fs::remove_dir(entry.path()).unwrap();
            } else {
                fs::remove_file(entry.path()).unwrap();
            }
        }
        fs::remove_dir(&self.0).unwrap();
    }
}

struct Fixture {
    dir: Scratch,
    key: SigningKey,
    rows: Vec<Value>,
}
impl Fixture {
    fn new() -> Self {
        let dir = Scratch::new();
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
        for name in [INDEX, "RBM-0003.json", "RBM-0008.json"] {
            let bytes = fs::read(self.path(name)).unwrap();
            fs::write(
                self.path(&format!("{name}.sig")),
                other.sign(&bytes).to_bytes(),
            )
            .unwrap();
        }
        assert!(verify(self.dir.path(), &other.verifying_key()).is_ok());
        self.refused("invalid signature for catalogue.json");
    }
}
#[test]
fn committed_catalogue() {
    let component = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let signed = component.join("catalogue");
    let catalogue = VerifiedCatalogue::load(&signed).unwrap();
    assert_eq!(
        catalogue.digest(),
        "c8453699eba981dfe403287df0a1511537d7ffcd80cac87dfd322d589c63c9f1"
    );
    assert_eq!(catalogue.models().len(), 2);
    for name in ["RBM-0003.json", "RBM-0008.json"] {
        assert_eq!(
            fs::read(signed.join(name)).unwrap(),
            fs::read(component.join("catalogue-src").join(name)).unwrap(),
            "{name} differs from its reviewed source"
        );
    }

    let copy = Scratch::new();
    for entry in fs::read_dir(signed).unwrap().map(Result::unwrap) {
        fs::copy(entry.path(), copy.path().join(entry.file_name())).unwrap();
    }
    VerifiedCatalogue::load(copy.path()).unwrap();
    for name in [INDEX, "RBM-0003.json", "RBM-0008.json"] {
        for suffix in ["", ".sig"] {
            let path = copy.path().join(format!("{name}{suffix}"));
            let mut bytes = fs::read(&path).unwrap();
            bytes[0] ^= 1;
            fs::write(&path, &bytes).unwrap();
            let reason = if name != INDEX && suffix.is_empty() {
                format!("digest mismatch for {name}")
            } else {
                format!("invalid signature for {name}")
            };
            assert_eq!(VerifiedCatalogue::load(copy.path()).unwrap_err(), reason);
            bytes[0] ^= 1;
            fs::write(&path, bytes).unwrap();
            VerifiedCatalogue::load(copy.path()).unwrap();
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
        ("hardware", "other chip", "issued key reused"),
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
    let temp = Scratch::new();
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

fn reviewed_fixture() -> Fixture {
    let mut f = Fixture::new();
    f.rows = vec![
        serde_json::from_slice(include_bytes!("../../../../catalogue-src/RBM-0003.json")).unwrap(),
        serde_json::from_slice(include_bytes!("../../../../catalogue-src/RBM-0008.json")).unwrap(),
    ];
    f.publish();
    f
}

fn usb<'a>(vendor: &'a str, product: &'a str) -> Attachment<'a> {
    Attachment {
        bus: Some(crate::store::Bus::Usb),
        vendor_id: Some(vendor),
        product_id: Some(product),
        ..Default::default()
    }
}

#[test]
fn passive_matching_table() {
    use crate::store::{Bus, Eligibility};
    let f = reviewed_fixture();
    let c = f.load().unwrap();
    for (case, input, keys, eligibility, revision) in [
        (
            "puck",
            usb("1546", "01a7"),
            vec!["RBM-0003"],
            Eligibility::Eligible,
            Some("1"),
        ),
        (
            "bare bridge",
            usb("10c4", "ea60"),
            vec!["RBM-0008"],
            Eligibility::Pending,
            None,
        ),
        (
            "stock descriptor",
            Attachment {
                driver: Some("cp210x"),
                descriptor: Some("CP2102N USB to UART Bridge Controller"),
                ..usb("10c4", "ea60")
            },
            vec!["RBM-0008"],
            Eligibility::Pending,
            None,
        ),
        (
            "lookalike",
            Attachment {
                descriptor: Some("unrelated USB instrument"),
                ..usb("10c4", "ea60")
            },
            vec!["RBM-0008"],
            Eligibility::Pending,
            None,
        ),
        (
            "unknown serial device",
            Attachment {
                driver: Some("usbserial"),
                ..usb("ffff", "0001")
            },
            vec![],
            Eligibility::Unassigned,
            None,
        ),
        (
            "no evidence",
            Attachment::default(),
            vec![],
            Eligibility::Unassigned,
            None,
        ),
        (
            "other bus",
            Attachment {
                bus: Some(Bus::Pci),
                ..usb("1546", "01a7")
            },
            vec![],
            Eligibility::Unassigned,
            None,
        ),
    ] {
        let m = c.match_attachment(&input, None);
        assert_eq!(m.candidate_keys, keys, "{case}");
        assert_eq!(m.eligibility, eligibility, "{case}");
        assert_eq!(m.profile_revision.as_deref(), revision, "{case}");
        assert!(m.retained_model.is_none() && m.warning.is_none());
        let expected = match input.bus {
            Some(Bus::Usb) => BTreeMap::from([
                ("bus".into(), "usb".into()),
                ("vendor_id".into(), input.vendor_id.unwrap().into()),
                ("product_id".into(), input.product_id.unwrap().into()),
            ]),
            Some(Bus::Pci) => BTreeMap::from([("bus".into(), "pci".into())]),
            _ => BTreeMap::new(),
        };
        assert_eq!(m.match_inputs, expected, "{case}");
    }
}

#[test]
fn negative_rule_and_ambiguous_candidates() {
    use crate::store::Eligibility;
    let mut f = reviewed_fixture();
    let pair = json!({"vendor_id":"10c4","product_id":"ea60"});
    f.rows[0]["positive_usb"] = pair;
    f.publish();
    let input = usb("10c4", "ea60");
    // The explicit non-match on the puck still excludes it.
    assert_eq!(
        f.load()
            .unwrap()
            .match_attachment(&input, None)
            .candidate_keys,
        ["RBM-0008"]
    );
    f.rows[0]["negative_usb"]["product_id"] = "0000".into();
    f.publish();
    let m = f.load().unwrap().match_attachment(&input, None);
    assert_eq!(m.candidate_keys, ["RBM-0003", "RBM-0008"]);
    assert_eq!(m.eligibility, Eligibility::Pending);
    assert_eq!(m.profile_revision, None);
}

#[test]
fn use_only_constrained_passive_strings() {
    let mut f = reviewed_fixture();
    f.rows[1]["positive_usb"]["driver"] = "driver-A".into();
    f.rows[1]["positive_usb"]["descriptor"] = "stock".into();
    f.publish();
    let c = f.load().unwrap();
    let mut input = Attachment {
        driver: Some("driver-A"),
        descriptor: Some("stock"),
        ..usb("10c4", "ea60")
    };
    let m = c.match_attachment(&input, None);
    assert_eq!(m.candidate_keys, ["RBM-0008"]);
    assert_eq!(m.match_inputs["driver"], "driver-A");
    assert_eq!(m.match_inputs["descriptor"], "stock");
    input.descriptor = None;
    let m = c.match_attachment(&input, None);
    assert!(m.candidate_keys.is_empty());
    assert!(!m.match_inputs.contains_key("descriptor"));
}

#[test]
fn withdrawn_model_new_and_already_in_use() {
    use crate::store::Eligibility;
    let mut f = reviewed_fixture();
    f.rows[0]["status"] = "withdrawn".into();
    f.publish();
    let c = f.load().unwrap();
    let input = usb("1546", "01a7");
    for current in [None, Some("RBM-0003"), Some("RBM-0008")] {
        let m = c.match_attachment(&input, current);
        assert_eq!(m.candidate_keys, ["RBM-0003"]);
        assert_eq!(m.eligibility, Eligibility::Refused);
        if current == Some("RBM-0003") {
            assert_eq!(m.retained_model.as_deref(), current);
            assert_eq!(
                m.warning.as_deref(),
                Some("RBM-0003 is withdrawn; existing use continues")
            );
        } else {
            assert!(m.retained_model.is_none() && m.warning.is_none());
        }
    }
}

#[test]
fn authenticated_nested_duplicate_and_truncated_model() {
    let f = Fixture::new();
    let valid = String::from_utf8(fs::read(f.path("RBM-0003.json")).unwrap()).unwrap();
    let duplicate = valid.replacen("\"vendor_id\":", "\"vendor_id\":\"abcd\",\"vendor_id\":", 1);
    for (bytes, reason) in [
        (duplicate.as_bytes(), "duplicate field"),
        (
            &valid.as_bytes()[..valid.len() - 1],
            "invalid catalogue JSON",
        ),
    ] {
        f.signed("RBM-0003.json", bytes);
        let mut index = f.index();
        index["models"][0]["sha256"] = hex::encode(Sha256::digest(bytes)).into();
        f.signed(INDEX, &serde_json::to_vec(&index).unwrap());
        f.refused(reason);
    }
}
