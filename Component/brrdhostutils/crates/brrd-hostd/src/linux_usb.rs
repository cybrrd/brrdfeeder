// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::inventory::{Change, InventorySource, Usb};
use super::*;
use rustix::net::{
    self, AddressFamily, RecvFlags, SocketFlags, SocketType,
    netlink::{KOBJECT_UEVENT, SocketAddrNetlink},
};
use std::{fs, os::fd::OwnedFd, path::Path};

#[derive(Default)]
pub(super) struct LinuxUsb {
    fd: Option<OwnedFd>,
}
fn attribute(path: &Path, name: &str, radix: u32) -> Result<u16> {
    Ok(u16::from_str_radix(
        fs::read_to_string(path.join(name))?.trim(),
        radix,
    )?)
}
pub(super) fn usb_at(path: &Path) -> Result<Usb> {
    Ok(Usb {
        driver: fs::read_link(path.join("driver"))
            .ok()
            .and_then(|p| p.file_name()?.to_str().map(str::to_owned)),
        product_name: report::read_regular(&path.join("product"), 4096)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .map(|s| s.trim_end().to_string())
            .filter(|s| !s.is_empty()),
        bus: attribute(path, "busnum", 10)?,
        number: attribute(path, "devnum", 10)?,
        vendor: attribute(path, "idVendor", 16)?,
        product: attribute(path, "idProduct", 16)?,
    })
}
fn decode(data: &[u8]) -> Result<Option<Change>> {
    let mut fields = std::collections::BTreeMap::new();
    for pair in data
        .split(|b| *b == 0)
        .filter_map(|s| std::str::from_utf8(s).ok())
        .filter_map(|s| s.split_once('='))
    {
        fields.insert(pair.0, pair.1);
    }
    if fields.get("DEVTYPE") != Some(&"usb_device") || fields.get("SUBSYSTEM") != Some(&"usb") {
        return Ok(None);
    }
    let add = match fields.get("ACTION") {
        Some(&"add") => true,
        Some(&"remove") => false,
        _ => return Ok(None),
    };
    let get = |k| fields.get(k).copied().ok_or("incomplete USB notification");
    let mut ids = get("PRODUCT")?.split('/');
    let mut change = Change {
        add,
        usb: Usb {
            driver: None,
            product_name: None,
            bus: get("BUSNUM")?.parse()?,
            number: get("DEVNUM")?.parse()?,
            vendor: u16::from_str_radix(ids.next().ok_or("missing vendor")?, 16)?,
            product: u16::from_str_radix(ids.next().ok_or("missing product")?, 16)?,
        },
    };
    // A remove event can outlive its sysfs entry. Only enrich an add whose
    // current USB identity agrees with the kernel notification.
    if add
        && let Some(name) = fields.get("DEVPATH").and_then(|p| Path::new(p).file_name())
        && let Ok(usb) = usb_at(&Path::new("/sys/bus/usb/devices").join(name))
        && usb.descriptor() == change.usb.descriptor()
    {
        change.usb = usb;
    }
    Ok(Some(change))
}
impl InventorySource for LinuxUsb {
    fn subscribe(&mut self) -> Result<()> {
        let fd = net::socket_with(
            AddressFamily::NETLINK,
            SocketType::DGRAM,
            SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
            Some(KOBJECT_UEVENT),
        )?;
        net::bind(&fd, &SocketAddrNetlink::new(0, 1))?;
        self.fd = Some(fd);
        Ok(())
    }
    fn scan(&mut self) -> Result<Vec<Usb>> {
        let mut devices = Vec::new();
        for entry in fs::read_dir("/sys/bus/usb/devices")? {
            let path = entry?.path();
            // Interface entries share the bus directory and contain a colon.
            if path
                .file_name()
                .is_some_and(|n| n.as_encoded_bytes().contains(&b':'))
            {
                continue;
            }
            devices.push(usb_at(&path)?);
        }
        Ok(devices)
    }
    fn drain(&mut self) -> Result<Vec<Change>> {
        let fd = self.fd.as_ref().ok_or("subscription unavailable")?;
        let mut out = Vec::new();
        let mut bytes = [0u8; 8192];
        for _ in 0..4096 {
            let (received, total, addr) = match net::recvfrom(fd, &mut bytes[..], RecvFlags::TRUNC)
            {
                Ok(result) => result,
                Err(rustix::io::Errno::AGAIN) => return Ok(out),
                Err(e) => return Err(e.into()),
            };
            if !addr
                .and_then(|a| SocketAddrNetlink::try_from(a).ok())
                .is_some_and(|a| a.pid() == 0)
            {
                continue;
            }
            if total > received {
                return Err("truncated kernel notification".into());
            }
            if let Some(e) = decode(&bytes[..received])? {
                out.push(e);
            }
        }
        Err("notification backlog exceeds observation limit".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kernel_usb_event_shape() -> Result<()> {
        let wire=b"add@/devices/usb1/1-2\0ACTION=add\0DEVTYPE=usb_device\0SUBSYSTEM=usb\0PRODUCT=10c4/ea60/100\0BUSNUM=001\0DEVNUM=003\0";
        let event = decode(wire)?.unwrap();
        assert!(event.add);
        assert_eq!(event.usb.descriptor(), "USB 001/003 10c4:ea60");
        assert!(
            decode(b"DEVTYPE=usb_interface\0SUBSYSTEM=usb\0")
                .unwrap()
                .is_none()
        );
        assert!(decode(b"DEVTYPE=usb_device\0SUBSYSTEM=usb\0ACTION=remove\0").is_err());
        Ok(())
    }
}
