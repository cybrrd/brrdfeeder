// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

pub(crate) trait StatusSources {
    fn report(&mut self) -> Result<Vec<u8>>;
    fn unit(&mut self, name: ContainerName) -> Result<Unit>;
}
#[derive(Default)]
pub(crate) struct LinuxStatus;
pub(crate) struct Unit {
    pub runtime: Runtime,
    pub invocation: Option<String>,
    pub transition_ms: Option<u64>,
    pub cause: Option<String>,
    pub cgroup: Option<String>,
}
pub(crate) const STATUS: &str = "/var/lib/brrdfeeder-status/status.json";

pub(crate) fn console_uid() -> Result<u32> {
    let passwd = std::fs::read_to_string("/etc/passwd")?;
    passwd
        .lines()
        .map(|line| line.split(':').collect::<Vec<_>>())
        .find(|p| p.first() == Some(&"brrdhouse"))
        .and_then(|p| p.get(2)?.parse::<u32>().ok())
        .ok_or_else(|| "console user unavailable".into())
}
impl StatusSources for LinuxStatus {
    fn report(&mut self) -> Result<Vec<u8>> {
        report::read_status(Path::new(STATUS))
    }
    fn unit(&mut self, name: ContainerName) -> Result<Unit> {
        // Bound the local query even if a supervised manager becomes unresponsive.
        let mut cmd = Command::new("/usr/bin/timeout");
        cmd.args(["2", "/usr/bin/systemctl", "--no-pager"]);
        let name = match name {
            ContainerName::Engine => "brrdfeeder-engine.service",
            ContainerName::Brrdhouse => {
                let uid = console_uid()?;
                cmd.arg("--user")
                    .env("XDG_RUNTIME_DIR", format!("/run/user/{uid}"))
                    .env(
                        "DBUS_SESSION_BUS_ADDRESS",
                        format!("unix:path=/run/user/{uid}/bus"),
                    );
                "brrdhouse.service"
            }
        };
        let out = cmd.args(["show",name,"--property=LoadState,ActiveState,InvocationID,StateChangeTimestampMonotonic,Result,ControlGroup"]).output()?;
        if !out.status.success() {
            return Err("unit query failed".into());
        }
        let fields: BTreeMap<_, _> = std::str::from_utf8(&out.stdout)?
            .lines()
            .filter_map(|l| l.split_once('='))
            .collect();
        if fields.get("LoadState") != Some(&"loaded") {
            return Err("unit unavailable".into());
        }
        let runtime = match fields.get("ActiveState").copied() {
            Some("active" | "reloading") => Runtime::Running,
            Some("activating") => Runtime::Starting,
            Some("inactive") => Runtime::Stopped,
            Some("failed") => Runtime::Failed,
            _ => Runtime::Unknown,
        };
        let invocation = fields
            .get("InvocationID")
            .filter(|s| {
                s.len() == 32
                    && s.bytes().all(|b| b.is_ascii_hexdigit())
                    && s.bytes().any(|b| b != b'0')
            })
            .map(|s| s.to_string());
        let cause = fields
            .get("Result")
            .filter(|s| {
                matches!(runtime, Runtime::Failed | Runtime::Stopped)
                    && matches!(
                        **s,
                        "exit-code" | "signal" | "timeout" | "watchdog" | "oom-kill" | "core-dump"
                    )
            })
            .map(|s| s.to_string());
        Ok(Unit {
            runtime,
            invocation,
            cause,
            transition_ms: None,
            cgroup: fields
                .get("ControlGroup")
                .filter(|s| s.starts_with('/') && s.len() > 1 && !s.contains(".."))
                .map(|s| s.to_string()),
        })
    }
}
