// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::inventory::Usb;
use super::*;
use std::{
    fs,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(super) struct Mapping {
    pub usb: Option<Usb>,
    pub alias: bool,
    pub runtime: bool,
    pub rules: Vec<String>,
    pub holder: Option<String>,
    pub same_host_node: bool,
}
pub(super) trait MappingSource {
    fn mapping(&mut self, engine: Option<&Unit>) -> Result<Mapping>;
}
pub(super) struct Legacy;
fn character(path: &Path) -> Result<Option<u64>> {
    match fs::metadata(path) {
        Ok(m) => Ok(m.file_type().is_char_device().then(|| m.rdev())),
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
impl MappingSource for Legacy {
    fn mapping(&mut self, engine: Option<&Unit>) -> Result<Mapping> {
        let alias = character(Path::new("/dev/cybrrd_gps"))?;
        let runtime = character(Path::new("/run/brrdfeeder-gps/device"))?;
        // The runtime helper can install a /dev/null placeholder.
        let runtime = runtime.filter(|&d| d != rustix::fs::makedev(1, 3));
        let Some(dev) = runtime.or(alias) else {
            return Ok(Mapping::default());
        };
        let sys = fs::canonicalize(format!(
            "/sys/dev/char/{}:{}",
            rustix::fs::major(dev),
            rustix::fs::minor(dev)
        ))?;
        let usb = sys
            .ancestors()
            .find(|p| p.join("idVendor").is_file())
            .map(super::linux_usb::usb_at)
            .transpose()?;
        let mut rules = Vec::new();
        if let Some(usb) = &usb
            && alias == Some(dev)
        {
            let vendor = format!("ATTRS{{idVendor}}==\"{:04x}\"", usb.vendor);
            let product = format!("ATTRS{{idProduct}}==\"{:04x}\"", usb.product);
            for folder in [
                "/etc/udev/rules.d",
                "/run/udev/rules.d",
                "/usr/lib/udev/rules.d",
            ] {
                let Ok(files) = fs::read_dir(folder) else {
                    continue;
                };
                for file in files.flatten() {
                    let path = file.path();
                    if path.extension().is_none_or(|s| s != "rules") {
                        continue;
                    }
                    let Ok(bytes) = report::read_regular(&path, 128 * 1024) else {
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
        }
        rules.sort();
        rules.dedup();
        let host = sys
            .file_name()
            .and_then(|name| fs::metadata(Path::new("/dev").join(name)).ok());
        let mut witness = PortWitness::Unknown;
        let mut holder = None;
        if let Some(unit) = engine
            && runtime == Some(dev)
        {
            witness = port_witness(unit, dev, host.as_ref());
            if witness != PortWitness::Unknown
                && LinuxStatus
                    .unit(ContainerName::Engine)
                    .is_ok_and(|u| u.runtime == Runtime::Running && u.invocation == unit.invocation)
            {
                holder = unit.invocation.clone();
            }
        }
        Ok(Mapping {
            usb,
            alias: alias == Some(dev),
            runtime: runtime == Some(dev),
            rules,
            holder,
            same_host_node: witness == PortWitness::HostNode,
        })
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
    let evidence = w.head().evidence.clone();
    let unavailable = result.is_err();
    let mapped = result.unwrap_or_default();
    let current = mapped.usb.as_ref().and_then(|u| {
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
    } else if unavailable {
        "Legacy mapping observation unavailable".into()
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
    if mapped.alias {
        reason.push_str("; legacy GPS link observed");
    }
    if !mapped.rules.is_empty() {
        reason.push_str("; matching rule files: ");
        reason.push_str(&mapped.rules.join(", "));
    }
    let refused_mapping = current.is_some_and(|d| d.eligibility == Eligibility::Refused);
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
    } else if attach.is_some() {
        SlotState::Ready
    } else if unavailable || !candidates.is_empty() {
        SlotState::Faulted
    } else {
        SlotState::Empty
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
    let same = old == Some(&gps)
        && old.is_some_and(|s| {
            s.evidence.writer_id == evidence.writer_id && s.evidence.reason == reason
        });
    if same && method == Method::Event {
        return Ok(());
    }
    let event = if same {
        record(
            EventKind::Rollup,
            Source::Host,
            method,
            now,
            &reason,
            json!({"start_ms":now.ms,"end_ms":now.ms,"count":1}),
            vec![put(Row::Slot(gps))],
        )?
    } else {
        record(
            EventKind::SlotChanged,
            Source::Host,
            method,
            now,
            &reason,
            json!({"slot":"gps","binding_gen":generation}),
            vec![put(Row::Slot(gps))],
        )?
    };
    w.publish(&[event], now)
}
