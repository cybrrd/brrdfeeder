// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use brrd_core::store::Method;
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use std::{
    mem::MaybeUninit,
    os::fd::OwnedFd,
    path::{Path, PathBuf},
};

pub(super) struct Watch {
    path: PathBuf,
    fd: Option<OwnedFd>,
}
impl Watch {
    pub(super) fn new(path: &Path) -> Self {
        Self {
            path: path.into(),
            fd: None,
        }
    }
    // A missing directory may be created later. Re-open the file on installation,
    // replacement or overflow, including the instant the watch becomes available.
    pub(super) fn changed(&mut self) -> Option<Method> {
        if self.fd.is_none() {
            let Ok(fd) = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC) else {
                return None;
            };
            let parent = self.path.parent()?;
            if inotify::add_watch(
                &fd,
                parent,
                WatchFlags::CREATE
                    | WatchFlags::MOVED_TO
                    | WatchFlags::MOVED_FROM
                    | WatchFlags::DELETE
                    | WatchFlags::CLOSE_WRITE
                    | WatchFlags::DELETE_SELF
                    | WatchFlags::MOVE_SELF,
            )
            .is_err()
            {
                return None;
            }
            self.fd = Some(fd);
            return Some(Method::Reconcile);
        }
        let mut bytes = [MaybeUninit::uninit(); 8192];
        let fd = self.fd.as_ref()?;
        let mut events = inotify::Reader::new(fd, &mut bytes);
        let mut changed = None;
        loop {
            match events.next() {
                Ok(e)
                    if e.events().intersects(
                        ReadFlags::IGNORED | ReadFlags::DELETE_SELF | ReadFlags::MOVE_SELF,
                    ) =>
                {
                    self.fd = None;
                    return Some(Method::Reconcile);
                }
                Ok(e) => {
                    if e.events().contains(ReadFlags::QUEUE_OVERFLOW) {
                        changed = Some(Method::Reconcile);
                    } else if changed.is_none()
                        && e.file_name().is_some_and(|s| {
                            Some(s.to_bytes())
                                == self.path.file_name().map(|n| n.as_encoded_bytes())
                        })
                    {
                        changed = Some(Method::Event);
                    }
                }
                Err(rustix::io::Errno::AGAIN) => return changed,
                Err(_) => {
                    self.fd = None;
                    return Some(Method::Reconcile);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacement_after_watch_installation() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("status.json");
        let mut watch = Watch::new(&file);
        assert_eq!(watch.changed(), Some(Method::Reconcile));
        let temp = dir.path().join("status.new");
        std::fs::write(&temp, b"{}")?;
        assert_eq!(watch.changed(), None);
        std::fs::rename(&temp, &file)?;
        assert_eq!(watch.changed(), Some(Method::Event));
        assert_eq!(watch.changed(), None);
        Ok(())
    }
}
