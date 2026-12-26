// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Operator-run hardware test. Default/non-root execution opens NO resources.
//! Uses a child executable with the same file caps as the image, UID 1001:20,
//! and only the three capability bounding bits. Never steps the host clock.
#![cfg(target_os = "linux")]
use caps::{CapSet, Capability};
use std::{
    fs,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    process::Command,
};
#[allow(dead_code, unused_assignments, clippy::manual_is_multiple_of)]
#[path = "../src/nl80211.rs"]
mod nl80211;

#[test]
fn uid1001_privileged_resources() {
    // SAFETY: geteuid has no arguments or side effects.
    if unsafe { libc::geteuid() } != 0 || std::env::var("D5_HARDWARE_PROOF").as_deref() != Ok("1") {
        eprintln!("SKIP PRIV1 hardware: requires root plus D5_HARDWARE_PROOF=1 and dedicated test devices");
        return;
    }
    for key in [
        "D5_WIFI_INTERFACE",
        "D5_GPS_DEVICE",
        "D5_HCI_INDEX",
        "D5_RFKILL_DEVICE",
    ] {
        assert!(std::env::var(key).is_ok(), "missing {key}");
    }
    let dir = std::env::temp_dir().join(format!("d5-privilege-proof-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    let executable = dir.join("probe");
    fs::copy(std::env::current_exe().unwrap(), &executable).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(Command::new("setcap")
        .args(["cap_net_admin,cap_net_raw,cap_sys_time=ep"])
        .arg(&executable)
        .status()
        .unwrap()
        .success());
    let mut child = Command::new(&executable);
    child
        .args(["--exact", "privileged_resource_child", "--nocapture"])
        .env("D5_PRIV_CHILD", "1");
    // SAFETY: only async-signal-safe syscalls between fork and exec; no logging
    // or allocation in the callback. Mutation is confined to this child.
    unsafe {
        child.pre_exec(|| {
            for cap in 0..=40 {
                if ![12, 13, 25].contains(&cap)
                    && libc::prctl(libc::PR_CAPBSET_DROP, cap, 0, 0, 0) != 0
                {
                    return Err(std::io::Error::last_os_error());
                }
            }
            if libc::setgroups(0, std::ptr::null()) != 0
                || libc::setgid(20) != 0
                || libc::setuid(1001) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let status = child.status().unwrap();
    fs::remove_file(&executable).unwrap();
    fs::remove_dir(&dir).unwrap();
    assert!(status.success(), "UID/file-cap/resource proof failed");
}

#[test]
fn privileged_resource_child() {
    if std::env::var("D5_PRIV_CHILD").as_deref() != Ok("1") {
        return;
    }
    // SAFETY: read-only uid/gid checks.
    assert_eq!(unsafe { libc::geteuid() }, 1001);
    assert_eq!(unsafe { libc::getegid() }, 20);
    let expected = [
        Capability::CAP_NET_ADMIN,
        Capability::CAP_NET_RAW,
        Capability::CAP_SYS_TIME,
    ]
    .into_iter()
    .collect();
    assert_eq!(caps::read(None, CapSet::Bounding).unwrap(), expected);
    assert_eq!(caps::read(None, CapSet::Effective).unwrap(), expected);
    let iface = std::env::var("D5_WIFI_INTERFACE").unwrap();
    assert!(!iface.contains('/') && !iface.is_empty());
    let index: u32 = fs::read_to_string(format!("/sys/class/net/{iface}/ifindex"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    nl80211::establish_monitor_mode(index).unwrap();
    assert!(nl80211::interface_is_monitor(index).unwrap());
    let _pcap = pcap::Capture::from_device(iface.as_str())
        .unwrap()
        .promisc(true)
        .timeout(100)
        .open()
        .unwrap();
    use std::os::unix::fs::OpenOptionsExt;
    let _gps = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
        .open(std::env::var("D5_GPS_DEVICE").unwrap())
        .unwrap();
    let _rfkill = fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(std::env::var("D5_RFKILL_DEVICE").unwrap())
        .unwrap();
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    #[repr(C)]
    struct HciAddr {
        family: libc::sa_family_t,
        index: u16,
        channel: u16,
    }
    let index = std::env::var("D5_HCI_INDEX")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    // SAFETY: fixed Linux HCI sockaddr; OwnedFd guarantees close. No commands,
    // scans or rfkill events are sent; binding requires a dedicated DOWN HCI.
    let raw = unsafe {
        libc::socket(
            libc::AF_BLUETOOTH,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            1,
        )
    };
    assert!(raw >= 0, "HCI socket: {}", std::io::Error::last_os_error());
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    let addr = HciAddr {
        family: libc::AF_BLUETOOTH as libc::sa_family_t,
        index,
        channel: 1,
    };
    assert_eq!(
        unsafe {
            libc::bind(
                fd.as_raw_fd(),
                (&addr as *const HciAddr).cast(),
                std::mem::size_of::<HciAddr>() as libc::socklen_t,
            )
        },
        0,
        "HCI USER bind: {}",
        std::io::Error::last_os_error()
    );
    println!("OBSERVED UID=1001 GID=20 exact bounding/effective caps; nl80211 monitor + pcap + GPS tty + HCI USER + rfkill open; clock NOT changed");
}

const ACTIVATE: &str = include_str!("../../../brrdfeeder/install/activate.sh");
const RULES: &str = include_str!("../../deploy/udev/99-cybrrd-brrdfeeder.rules");

#[test]
fn deployment_contract_is_nonroot_and_devices_are_not_world_writable() {
    let quadlet = include_str!("../../deploy/quadlet/brrdfeeder-engine.container");
    assert!(quadlet.contains("User=1001:20\n"));
    assert!(quadlet.contains("DropCapability=ALL\n"));
    assert!(quadlet.contains("AddCapability=CAP_NET_ADMIN CAP_NET_RAW CAP_SYS_TIME\n"));
    assert!(!quadlet
        .lines()
        .any(|l| l == "NoNewPrivileges=true" || l == "User=0:0"));
    assert!(quadlet.contains("LimitCORE=0"));
    {
        let rules = RULES;
        assert!(!rules.contains("MODE=\"0666\""));
        assert!(rules.contains("MODE=\"0660\""));
        assert!(rules.contains("GROUP=\"dialout\""));
    }
}

#[test]
fn customer_udev_is_the_verbatim_hardened_block() {
    assert!(ACTIVATE.contains("install -m 0644 99-cybrrd-brrdfeeder.rules /etc/udev/rules.d/"));
    let rules = RULES;
    let candidate = rules.lines().find(|line| line.contains("10c4")).unwrap();
    assert!(candidate.contains("ea60") && candidate.contains("brrdfeeder-gps-runtime.service"));
    assert!(!candidate.contains("SYMLINK") && !candidate.contains("MODE"));
    let expected = ["01a5", "01a6", "01a7", "01a8", "01a9"].map(|product| format!(
        "SUBSYSTEM==\"tty\", ATTRS{{idVendor}}==\"1546\", ATTRS{{idProduct}}==\"{product}\", SYMLINK+=\"cybrrd_gps\", GROUP=\"dialout\", MODE=\"0660\"\n"
    )).join("");
    assert!(rules.contains(&expected));
    let devices: Vec<_> = rules
        .lines()
        .filter(|l| l.starts_with("SUBSYSTEM==") || l.starts_with("KERNEL=="))
        .collect();
    assert_eq!(devices.len(), 7); // two fixed + five GPS
    for rule in devices {
        assert!(
            rule.contains("GROUP=\"dialout\", MODE=\"0660\""),
            "unsafe device: {rule}"
        );
    }
    assert!(rules.contains("KERNEL==\"rfkill\", SUBSYSTEM==\"misc\""));
}

#[test]
fn customer_quadlet_has_the_nonroot_identity_contract() {
    let quadlet = include_str!("../../deploy/quadlet/brrdfeeder-engine.container");
    assert!(ACTIVATE.contains("User=$uid:$gid"));
    assert!(ACTIVATE.contains("PodmanArgs=--group-add=$dialout"));
    for line in [
        "User=1001:20", "PodmanArgs=--group-add=20",
        "DropCapability=ALL", "AddCapability=CAP_NET_ADMIN CAP_NET_RAW CAP_SYS_TIME",
        "ReadOnly=true", "LimitCORE=0", "Pull=never", "Network=host",
        "PodmanArgs=--cidfile=%t/%N.cid", "Notify=false",
        "Environment=BRRDFEEDER_IDENTITY_INVOCATION=${INVOCATION_ID}",
        "Volume=%t/brrdfeeder-identity:/run/brrdfeeder-identity:ro",
        "RuntimeDirectory=brrdfeeder-identity", "RuntimeDirectoryMode=0755",
        "RuntimeDirectoryPreserve=no",
        "ExecStartPre=-/usr/local/libexec/brrdfeeder-image-identity prepare %t/brrdfeeder-identity",
        "ExecStartPost=-/usr/local/libexec/brrdfeeder-image-identity resolve %t/brrdfeeder-identity %t/%N.cid",
        "AddDevice=/dev/rfkill:/dev/rfkill:rw",
        "AddDevice=/run/brrdfeeder-gps/device:/dev/cybrrd_gps:rw",
        "Environment=BRRDFEEDER_GPS_TRANSPORT=/dev/cybrrd_gps",
        "ExecStartPre=/usr/local/libexec/brrdfeeder-gps-runtime prepare",
        "Volume=/etc/brrdfeeder/secrets:/etc/brrdfeeder/secrets:ro",
        "Volume=/var/lib/brrdfeeder:/var/lib/brrdfeeder:rw",
        "Documentation=https://github.com/cybrrd/brrdfeeder",
    ] {
        assert!(quadlet.lines().any(|l| l == line), "missing customer contract: {line}");
    }
    assert!(!quadlet
        .lines()
        .any(|l| l == "User=0:0" || l == "NoNewPrivileges=true"));
    assert_eq!(
        quadlet.lines().filter(|l| l.starts_with("User=")).count(),
        1
    );
    assert_eq!(
        quadlet
            .lines()
            .filter(|l| l.starts_with("AddCapability="))
            .count(),
        1
    );
    assert_eq!(
        quadlet
            .lines()
            .filter(|l| l.starts_with("Image="))
            .collect::<Vec<_>>(),
        ["Image=localhost/brrdfeeder-engine:verified"]
    );
}

#[test]
fn customer_installs_the_canonical_identity_helper() {
    assert!(ACTIVATE.contains(
        "install -m 0755 brrdfeeder-image-identity.sh /usr/local/libexec/brrdfeeder-image-identity"
    ));
    assert!(include_str!("../../../brrdfeeder/release/assemble.py")
        .contains("brrdfeeder-image-identity.sh"));
}

#[test]
fn customer_identity_and_image_are_fail_closed() {
    let provision = include_str!("../../../brrdfeeder/install/provision.sh");
    for required in [
        "useradd --system --user-group --no-create-home",
        "getent passwd brrdfeeder",
        "$uid -gt 0",
        "$gid -gt 0",
        "install -d -m 0750 -o \"$uid\" -g \"$gid\" /var/lib/brrdfeeder",
        "os.fchmod(f.fileno(), 0o640)",
    ] {
        assert!(
            provision.contains(required),
            "missing safety boundary {required}"
        );
    }
    let installer = include_str!("../../../brrdfeeder/install/brrdfeeder-install.sh");
    assert!(installer.contains("hashlib.file_digest"));
    assert!(installer.contains("bad release signature"));
    assert!(installer.contains("wrong SHA-256"));
    assert!(installer.contains("run(\"podman\", \"image\", \"exists\""));
    assert!(
        installer.find("fetch(source or").unwrap() < installer.find("activate(candidate,").unwrap()
    );
}
