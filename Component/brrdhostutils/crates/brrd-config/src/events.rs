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
fn watch_terminal(
    input: &impl AsFd,
    output: &impl AsFd,
    done: &UnixStream,
    reader: thread::JoinHandle<io::Result<()>>,
) -> io::Result<()> {
    let mut fds = [
        PollFd::new(input, PollFlags::empty()),
        PollFd::new(output, PollFlags::empty()),
        PollFd::new(done, PollFlags::empty()),
    ];
    loop {
        match poll(&mut fds, None) {
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(error.into()),
            // Terminal loss takes precedence even when the reader just finished.
            Ok(_) if !fds[0].revents().is_empty() || !fds[1].revents().is_empty() => {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            Ok(_) => {
                return reader
                    .join()
                    .map_err(|_| io::Error::other("input worker panicked"))?;
            }
        }
    }
}

fn start_workers(sender: &Sender<Message>) -> io::Result<()> {
    let stdin = io::stdin();
    // Capture the same input terminal as crossterm before the first frame.
    let input = if stdin.is_terminal() {
        stdin.as_fd().try_clone_to_owned()?
    } else {
        File::open("/dev/tty")?.into()
    };
    let (peer, done) = UnixStream::pair()?;
    let events = sender.clone();
    let reader = thread::Builder::new().spawn(move || {
        let _peer = peer;
        read_input(&events)
    })?;
    let errors = sender.clone();
    thread::Builder::new().spawn(move || {
        if let Err(error) = watch_terminal(&input, &io::stdout(), &done, reader) {
            let _ = errors.send(Message::Error(error));
        }
    })?;
    Ok(())
}

/// A single input worker also schedules ticks, even during continuous input.
fn read_input(sender: &Sender<Message>) -> io::Result<()> {
    let interval = Duration::from_secs(1);
    let mut deadline = Instant::now() + interval;
    loop {
        if Instant::now() >= deadline {
            if sender.send(Message::Tick).is_err() {
                return Ok(());
            }
            deadline += interval;
        }
        if event::poll(deadline.saturating_duration_since(Instant::now()))?
            && sender.send(Message::Input(event::read()?)).is_err()
        {
            return Ok(());
        }
    }
}

pub fn start() -> Receiver<Message> {
    let (sender, receiver) = mpsc::channel();
    if let Err(error) = start_workers(&sender) {
        let _ = sender.send(Message::Error(error));
    }
    receiver
}

#[cfg(test)]
mod tests {
    use super::*;

    // Close all selected peers before entering poll. Readiness is persistent,
    // so the watcher sees the worker's teardown and the terminal loss together.
    fn reader_failure(input_gone: bool, output_gone: bool) -> io::ErrorKind {
        let (input, input_peer) = UnixStream::pair().unwrap();
        let (output_peer, output) = io::pipe().unwrap();
        let (peer, done) = UnixStream::pair().unwrap();
        if input_gone {
            drop(input_peer);
        }
        if output_gone {
            drop(output_peer);
        }
        let reader = thread::spawn(|| Err(io::Error::other("decoder failed")));
        drop(peer);
        watch_terminal(&input, &output, &done, reader)
            .unwrap_err()
            .kind()
    }

    #[test]
    fn terminal_loss_wins_over_reader_teardown() {
        for (input, output) in [(true, true), (true, false), (false, true)] {
            assert_eq!(
                reader_failure(input, output),
                io::ErrorKind::UnexpectedEof,
                "input gone = {input}, output gone = {output}"
            );
        }
    }

    #[test]
    fn teardown_alone_preserves_reader_error() {
        assert_eq!(reader_failure(false, false), io::ErrorKind::Other);
    }
}
