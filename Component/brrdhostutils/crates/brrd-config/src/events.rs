// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use crossterm::event::{self, Event};
use rustix::event::{PollFd, PollFlags, poll};
use std::{
    fs::File,
    io::{self, IsTerminal},
    os::{fd::AsFd, unix::net::UnixStream},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

pub enum Message {
    Input(Event),
    Tick,
    Error(io::Error),
}

// The decoder can stay inside read() on terminal EOF. Wait independently for
// descriptor errors, without consuming key bytes or waiting for writable space.
fn watch_terminal(errors: Sender<Message>) -> io::Result<UnixStream> {
    let stdin = io::stdin();
    // Capture the same input terminal as crossterm before the first frame.
    let input = if stdin.is_terminal() {
        stdin.as_fd().try_clone_to_owned()?
    } else {
        File::open("/dev/tty")?.into()
    };
    let (peer, done) = UnixStream::pair()?;
    thread::Builder::new().spawn(move || {
        let stdout = io::stdout();
        let mut fds = [
            PollFd::new(&input, PollFlags::empty()),
            PollFd::new(&stdout, PollFlags::empty()),
            PollFd::new(&done, PollFlags::empty()),
        ];
        loop {
            let error = match poll(&mut fds, None) {
                Err(rustix::io::Errno::INTR) => continue,
                Err(error) => error.into(),
                Ok(_) if !fds[2].revents().is_empty() => return,
                Ok(_) => io::ErrorKind::UnexpectedEof.into(),
            };
            let _ = errors.send(Message::Error(error));
            return;
        }
    })?;
    Ok(peer)
}

/// A single input worker also schedules ticks, even during continuous input.
pub fn start() -> Receiver<Message> {
    let (sender, receiver) = mpsc::channel();
    let watch = match watch_terminal(sender.clone()) {
        Ok(peer) => peer,
        Err(error) => {
            let _ = sender.send(Message::Error(error));
            return receiver;
        }
    };
    thread::spawn(move || {
        // Dropping the peer when the input worker exits releases its watcher.
        let _watch = watch;
        let interval = Duration::from_secs(1);
        let mut deadline = Instant::now() + interval;
        loop {
            if Instant::now() >= deadline {
                if sender.send(Message::Tick).is_err() {
                    break;
                }
                deadline += interval;
            }
            match event::poll(deadline.saturating_duration_since(Instant::now())) {
                Ok(true) => match event::read() {
                    Ok(event) => {
                        if sender.send(Message::Input(event)).is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        let _ = sender.send(Message::Error(error));
                        break;
                    }
                },
                Ok(false) => {}
                Err(error) => {
                    let _ = sender.send(Message::Error(error));
                    break;
                }
            }
        }
    });
    receiver
}
