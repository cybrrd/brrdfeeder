// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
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
    pub(super) fn changed(&mut self) -> bool {
        if self.fd.is_none() {
            let Ok(fd) = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC) else {
                return false;
            };
            let Some(parent) = self.path.parent() else {
                return false;
            };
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
                return false;
            }
            self.fd = Some(fd);
            return true;
        }
        let mut bytes = [MaybeUninit::uninit(); 8192];
        let Some(fd) = &self.fd else { return false };
        let mut events = inotify::Reader::new(fd, &mut bytes);
        let mut changed = false;
        loop {
            match events.next() {
                Ok(e)
                    if e.events().intersects(
                        ReadFlags::IGNORED | ReadFlags::DELETE_SELF | ReadFlags::MOVE_SELF,
                    ) =>
                {
                    self.fd = None;
                    return true;
                }
                Ok(e) => {
                    changed |= e.events().contains(ReadFlags::QUEUE_OVERFLOW)
                        || e.file_name().is_some_and(|s| {
                            Some(s.to_bytes())
                                == self.path.file_name().map(|n| n.as_encoded_bytes())
                        });
                }
                Err(rustix::io::Errno::AGAIN) => return changed,
                Err(_) => {
                    self.fd = None;
                    return true;
                }
            }
        }
    }
}
