// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::inventory::Usb;
use super::*;
use std::{
    fs,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Path, PathBuf},
};

#[derive(Default, PartialEq)]
pub(super) enum Alias {
    #[default]
    Unknown,
    Absent,
    Resolved,
}

#[derive(Default)]
pub(super) struct Mapping {
    pub usb: Option<Usb>,
    pub alias: Alias,
    pub runtime: bool,
    pub rules: Vec<String>,
    pub notes: Vec<String>,
    pub incomplete: bool,
    pub holder: Option<String>,
    pub same_host_node: bool,
}
pub(super) trait MappingSource {
    fn mapping(&mut self, engine: Option<&Unit>) -> Result<Mapping>;
}
pub(super) struct Legacy;
fn character(path: &Path) -> Result<Option<u64>> {
    match fs::metadata(path) {
        Ok(m) if m.file_type().is_char_device() => Ok(Some(m.rdev())),
        Ok(_) => Err("unexpected mapping node type".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
// Look only inside the witnessed unit cgroup. Compare open descriptor metadata;
// never open a tty, including through /proc. A missing witness leaves use unknown.
#[derive(Clone, Copy, PartialEq)]
enum PortWitness {
    Unknown,
    ContainerNode,
    HostNode,
}
fn port_witness(unit: &Unit, dev: u64, host: Option<&fs::Metadata>) -> PortWitness {
    let Some(group) = &unit.cgroup else {
        return PortWitness::Unknown;
    };
    if unit.runtime != Runtime::Running || unit.invocation.is_none() {
        return PortWitness::Unknown;
    }
    let mut pending = vec![Path::new("/sys/fs/cgroup").join(group.trim_start_matches('/'))];
    for _ in 0..64 {
        let Some(path) = pending.pop() else { break };
        if let Ok(pids) = fs::read_to_string(path.join("cgroup.procs")) {
            for pid in pids.lines().filter_map(|s| s.parse::<u32>().ok()) {
                let process = PathBuf::from(format!("/proc/{pid}"));
                if fs::read_link(process.join("exe")).ok().as_deref()
                    != Some(Path::new("/usr/local/bin/brrdfeeder-engine"))
                {
                    continue;
                }
                // A removed node may retain a recycled device number. Require a
                // live name in this process and the same inode as its open fd.
                if let Ok(files) = fs::read_dir(process.join("fd")) {
                    for fd in files.flatten() {
                        let Ok(name) = fs::read_link(fd.path()) else {
                            continue;
                        };
                        if name != Path::new("/dev/cybrrd_gps") {
                            continue;
                        }
                        let mapped = process.join("root/dev/cybrrd_gps");
                        if let (Ok(a), Ok(b)) = (fs::metadata(fd.path()), fs::metadata(mapped))
                            && a.file_type().is_char_device()
                            && a.rdev() == dev
                            && (a.dev(), a.ino()) == (b.dev(), b.ino())
                        {
                            // An OCI-created node can retain the same major/minor
                            // after a different receiver is assigned that number.
                            return if host.is_some_and(|h| (a.dev(), a.ino()) == (h.dev(), h.ino()))
                            {
                                PortWitness::HostNode
                            } else {
                                PortWitness::ContainerNode
                            };
                        }
                    }
                }
            }
        }
        if let Ok(children) = fs::read_dir(path) {
            pending.extend(
                children
                    .flatten()
                    .filter(|p| p.file_type().is_ok_and(|t| t.is_dir()))
                    .map(|p| p.path()),
            );
        }
    }
    PortWitness::Unknown
}
fn matching_rules(usb: &Usb) -> (Vec<String>, bool) {
    let mut rules = Vec::new();
    let mut incomplete = false;
    let vendor = format!("ATTRS{{idVendor}}==\"{:04x}\"", usb.vendor);
    let product = format!("ATTRS{{idProduct}}==\"{:04x}\"", usb.product);
    for folder in [
        "/etc/udev/rules.d",
        "/run/udev/rules.d",
        "/usr/lib/udev/rules.d",
    ] {
        let files = match fs::read_dir(folder) {
            Ok(files) => files,
            Err(e) => {
                incomplete |= e.kind() != std::io::ErrorKind::NotFound;
                continue;
            }
        };
        for file in files {
            let Ok(file) = file else {
                incomplete = true;
                continue;
            };
            let path = file.path();
            if path.extension().is_none_or(|s| s != "rules") {
                continue;
            }
            let Ok(bytes) = report::read_regular(&path, 128 * 1024) else {
                incomplete = true;
                continue;
            };
            if String::from_utf8_lossy(&bytes).lines().any(|line| {
                let clause = line
                    .split('#')
                    .next()
                    .unwrap_or("")
                    .replace([' ', '\t'], "");
                clause.contains(&vendor)
                    && clause.contains(&product)
                    && clause.contains("SYMLINK+=\"cybrrd_gps\"")
            }) {
                rules.push(
                    file.file_name()
                        .to_string_lossy()
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || ".-_".contains(*c))
                        .take(128)
                        .collect(),
                );
            }
        }
    }
    rules.sort();
    rules.dedup();
    (rules, incomplete)
}

struct Node {
    usb: Option<Usb>,
    host: Option<fs::Metadata>,
}

fn node(dev: u64) -> Result<Node> {
    let sys = fs::canonicalize(format!(
        "/sys/dev/char/{}:{}",
        rustix::fs::major(dev),
        rustix::fs::minor(dev)
    ))?;
    let host = sys
        .file_name()
        .and_then(|name| fs::metadata(Path::new("/dev").join(name)).ok());
    let mut usb = None;
    for parent in sys.ancestors() {
        if parent.join("idVendor").try_exists()? {
            usb = Some(super::linux_usb::usb_at(parent)?);
            break;
        }
    }
    Ok(Node { usb, host })
}

impl Mapping {
    fn observe<T>(&mut self, name: &str, result: Result<T>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(e) => {
                self.incomplete = true;
                let cause = if e
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
                {
                    "access denied"
                } else {
                    "unavailable"
                };
                self.notes.push(format!("{name} {cause}"));
                None
            }
        }
    }

    pub(super) fn collect(alias: &Path, runtime: &Path, engine: Option<&Unit>) -> Self {
        let mut m = Self::default();
        let link = m.observe("GPS alias", character(alias));
        let endpoint = m.observe("runtime mapping", character(runtime));
        let alias_dev = link.flatten();
        // Following a dangling symlink also gives ENOENT. Require absence
        // of the directory entry itself before using it as negative evidence.
        if alias_dev.is_some() {
            m.alias = Alias::Resolved;
        } else {
            match fs::symlink_metadata(alias) {
                Ok(meta) if meta.is_symlink() => {
                    m.notes
                        .push("legacy GPS link observed, target unresolved".into());
                    m.incomplete = true;
                }
                Err(e) if link == Some(None) && e.kind() == std::io::ErrorKind::NotFound => {
                    m.alias = Alias::Absent;
                    m.notes.push("GPS alias absent".into());
                }
                _ if link == Some(None) => {
                    m.incomplete = true;
                    m.notes.push("GPS alias unavailable".into());
                }
                _ => {}
            }
        }
        let runtime_dev = endpoint
            .flatten()
            .filter(|&dev| dev != rustix::fs::makedev(1, 3));
        m.runtime = runtime_dev.is_some();
        if let Some(value) = endpoint {
            m.notes.push(
                match (value, runtime_dev) {
                    (None, _) => "runtime mapping absent",
                    (Some(_), None) => "runtime placeholder observed",
                    _ => "runtime node observed",
                }
                .into(),
            );
        }
        let alias_node = alias_dev.and_then(|dev| m.observe("alias sysfs", node(dev)));
        if let Some(usb) = alias_node.as_ref().and_then(|n| n.usb.as_ref()) {
            m.notes.push(format!("alias targets {}", usb.descriptor()));
            let (rules, partial) = matching_rules(usb);
            m.rules = rules;
            if partial {
                m.notes.push("rule provenance incomplete".into());
            } else if m.rules.is_empty() {
                m.notes.push("no matching rule observed".into());
            }
        } else {
            m.notes.push("rule provenance unconfirmed".into());
        }
        // A readable link cannot establish a private runtime endpoint.
        let Some(dev) = runtime_dev else {
            return m;
        };
        let target = if alias_dev == Some(dev) {
            alias_node
        } else {
            if alias_dev.is_some() {
                m.notes.push("alias and runtime differ".into());
            }
            m.observe("runtime sysfs", node(dev))
        };
        let host = target.as_ref().and_then(|n| n.host.as_ref());
        if host.is_none() {
            m.notes.push("host node identity unavailable".into());
        }
        if let Some(unit) = engine {
            let witness = port_witness(unit, dev, host);
            if witness != PortWitness::Unknown
                && LinuxStatus
                    .unit(ContainerName::Engine)
                    .is_ok_and(|u| u.runtime == Runtime::Running && u.invocation == unit.invocation)
            {
                m.holder = unit.invocation.clone();
                m.same_host_node = witness == PortWitness::HostNode;
            }
        }
        m.usb = target.and_then(|n| n.usb);
        if m.usb.is_none() {
            m.incomplete = true;
            m.notes.push("runtime attachment unconfirmed".into());
        }
        m
    }
}

impl MappingSource for Legacy {
    fn mapping(&mut self, engine: Option<&Unit>) -> Result<Mapping> {
        Ok(Mapping::collect(
            Path::new("/dev/cybrrd_gps"),
            Path::new("/run/brrdfeeder-gps/device"),
            engine,
        ))
    }
}
/// Pair an independently witnessed engine holder with passive model evidence.
/// A withdrawn key previously identified on this attachment can survive a rule change.
fn held_model(
    catalogue: &brrd_core::catalogue::VerifiedCatalogue,
    usb: &Usb,
    previous: Option<&str>,
) -> (Option<String>, Option<String>) {
    let matched = usb.match_model(catalogue, previous);
    if matched.retained_model.is_some() {
        return (matched.retained_model, matched.warning);
    }
    if let [key] = matched.candidate_keys.as_slice()
        && catalogue
            .models()
            .iter()
            .any(|m| &m.key == key && m.strength == brrd_core::catalogue::Strength::Identified)
    {
        let current = usb.match_model(catalogue, Some(key));
        return (Some(key.clone()), current.warning);
    }
    (None, None)
}

pub(super) fn project(
    w: &mut Writer,
    catalogue: Option<&brrd_core::catalogue::VerifiedCatalogue>,
    src: &mut impl MappingSource,
    engine: Option<&Unit>,
    method: Method,
    clock: impl Fn() -> Stamp,
) -> Result<()> {
    let result = src.mapping(engine);
    let now = clock();
    // A failed inventory cannot confirm or clear the existing legacy slot.
    let covered = stored::<Coverage>(w, "coverage")?.into_iter().any(|c| {
        c.covered_source == Source::Host
            && c.coverage_state == CoverageState::Observing
            && c.evidence.writer_id == w.head().evidence.writer_id
            && c.evidence.boot_id == w.head().evidence.boot_id
            && c.last_positive_ms.is_some_and(|t| t <= now.ms)
            && c.deadline_ms.is_some_and(|t| t >= now.ms)
    });
    if !covered {
        return Ok(());
    }
    let devices = stored::<Device>(w, "devices")?;
    let boot = &w.head().evidence.boot_id;
    let candidates: Vec<_> = devices
        .iter()
        .filter(|d| d.evidence.boot_id == *boot && d.slot == Some(Slot::Gps))
        .collect();
    let prior = stored::<SlotStatus>(w, "slots")?;
    let old = prior.iter().find(|s| s.slot == Slot::Gps);
    let evidence = w.observation_evidence();
    let unavailable = !matches!(&result, Ok(m) if !m.incomplete);
    let mapped = result.unwrap_or_default();
    // A private runtime node can outlive the receiver. Only the covered
    // inventory and the link establish absence. Without a catalogue, any
    // unclassified USB device leaves candidacy open.
    let empty = candidates.is_empty()
        && mapped.alias == Alias::Absent
        && (catalogue.is_some() || devices.is_empty());
    let current = mapped.usb.as_ref().filter(|_| !empty).and_then(|u| {
        devices.iter().find(|d| {
            d.evidence.boot_id == *boot && d.details.get("descriptor") == Some(&u.descriptor())
        })
    });
    let attach = current.map(|d| d.attachment);
    let generation = attach.map(|a| {
        old.filter(|s| s.evidence.boot_id == *boot && s.attachment == Some(a))
            .and_then(|s| s.binding_gen)
            .unwrap_or(w.head().head_seq + 1)
    });
    let held = mapped.same_host_node
        && generation.is_some()
        && mapped.holder.is_some()
        && mapped.holder.as_ref() == engine.and_then(|u| u.invocation.as_ref());
    let mut reason = if held {
        "Engine holds receiver port".into()
    } else if mapped.holder.is_some() {
        "Engine holds mapped port; receiver attachment unconfirmed".into()
    } else {
        "Engine receiver unconfirmed".to_string()
    };
    let mut model = None;
    if held && let (Some(cat), Some(usb)) = (catalogue, mapped.usb.as_ref()) {
        let previous = old
            .filter(|s| {
                s.evidence.boot_id == *boot
                    && s.attachment == attach
                    && s.state == SlotState::Active
                    && s.binding_gen == generation
                    && s.engine_gen == generation
            })
            .and_then(|s| s.model_key.as_deref());
        let (key, warning) = held_model(cat, usb, previous);
        model = key;
        if let Some(warning) = warning {
            reason.push_str("; ");
            reason.push_str(&warning);
        }
    }
    if mapped.alias == Alias::Resolved {
        reason.push_str("; legacy GPS link observed");
    }
    if unavailable {
        reason.push_str("; ");
        reason.push_str(MAPPING_UNKNOWN);
    }
    for note in &mapped.notes {
        reason.push_str("; ");
        reason.push_str(note);
    }
    if mapped.holder.is_none() {
        reason.push_str("; port holder unconfirmed");
    }
    if !mapped.rules.is_empty() {
        reason.push_str("; matching rule files: ");
        reason.push_str(&mapped.rules.join(", "));
    }
    let refused_mapping = current.is_some_and(|d| d.eligibility == Eligibility::Refused);
    let pending = |d: &Device| {
        d.eligibility == Eligibility::Pending && d.candidate_keys.iter().any(|k| k == "RBM-0008")
    };
    let pending_bridge = current.map_or_else(
        || !candidates.is_empty() && candidates.iter().all(|d| pending(d)),
        pending,
    );
    let state = if held {
        SlotState::Active
    } else if !unavailable
        && (current.is_none() || refused_mapping)
        && !candidates.is_empty()
        && candidates
            .iter()
            .all(|d| d.eligibility == Eligibility::Refused)
    {
        reason.push_str("; all observed GPS candidates are withdrawn");
        SlotState::Unsupported
    } else if refused_mapping {
        reason.push_str("; mapped model is withdrawn for new use");
        SlotState::Faulted
    } else if pending_bridge {
        reason.insert_str(0, &format!("{PENDING_BRIDGE}; "));
        SlotState::Faulted
    } else if attach.is_some() {
        SlotState::Ready
    } else if empty {
        SlotState::Empty
    } else {
        SlotState::Faulted
    };
    let mut gps = SlotStatus {
        evidence: evidence.clone(),
        slot: Slot::Gps,
        implemented: Flag(true),
        binding_gen: generation,
        model_key: model,
        attachment: attach,
        selection: if attach.is_some() {
            Selection::Legacy
        } else {
            Selection::None
        },
        state,
        mapped_gen: if mapped.runtime { generation } else { None },
        transport_ref: mapped.runtime.then(|| "/run/brrdfeeder-gps/device".into()),
        engine_gen: if held { generation } else { None },
        next_action: None,
    };
    if let Some(s) = old {
        gps.evidence = s.evidence.clone();
    }
    // Keep the slot and the independently witnessed attachment owner atomic.
    let mut changes = Vec::new();
    for mut device in devices {
        let owner = if held && device.evidence.boot_id == *boot && Some(device.attachment) == attach
        {
            Owner::Engine
        } else if device.owner == Owner::Engine {
            Owner::Unknown
        } else {
            continue;
        };
        if device.owner != owner {
            device.owner = owner;
            changes.push(put(Row::Device(device)));
        }
    }
    let same = changes.is_empty()
        && old == Some(&gps)
        && old.is_some_and(|s| {
            s.evidence.writer_id == evidence.writer_id && s.evidence.reason == reason
        });
    if same && method == Method::Event {
        return Ok(());
    }
    changes.push(put(Row::Slot(gps)));
    let event = if same {
        record(
            EventKind::Rollup,
            Source::Host,
            method,
            now,
            &reason,
            json!({"start_ms":now.ms,"end_ms":now.ms,"count":1}),
            changes,
        )?
    } else {
        record(
            EventKind::SlotChanged,
            Source::Host,
            method,
            now,
            &reason,
            json!({"slot":"gps","binding_gen":generation}),
            changes,
        )?
    };
    w.publish(&[event], now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_alias_does_not_erase_the_runtime_node() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("link");
        std::os::unix::fs::symlink(&bad, &bad).unwrap();
        let found = Mapping::collect(&bad, Path::new("/dev/zero"), None);
        assert!(found.runtime && found.incomplete);
        assert!(
            found
                .notes
                .iter()
                .any(|note| note == "GPS alias unavailable")
        );
        assert!(found.holder.is_none());
    }

    #[test]
    fn placeholder_and_unreadable_mapping_are_distinct() {
        let missing = tempfile::tempdir().unwrap();
        let alias = Path::new("/dev/zero");
        let placeholder = Mapping::collect(alias, Path::new("/dev/null"), None);
        assert!(placeholder.alias == Alias::Resolved && !placeholder.runtime);
        assert!(
            placeholder
                .notes
                .iter()
                .any(|note| note == "runtime placeholder observed")
        );
        let unknown = Mapping::collect(alias, missing.path(), None);
        assert!(unknown.alias == Alias::Resolved && unknown.incomplete && !unknown.runtime);
        assert!(
            unknown
                .notes
                .iter()
                .any(|note| note == "runtime mapping unavailable")
        );
    }
}
