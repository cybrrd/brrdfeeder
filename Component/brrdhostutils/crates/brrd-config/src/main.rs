// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use brrd_config::{
    app::App,
    events::{self, Message},
    terminal::TerminalGuard,
};
use brrd_core::SystemReader;
use crossterm::event::Event;
use ratatui::{Terminal, backend::CrosstermBackend};
use std::{
    io::{self, Write},
    process::ExitCode,
};

const TERMINAL_GONE: u8 = 3;

fn run() -> io::Result<()> {
    let _guard = TerminalGuard::enter()?;
    let mut stdout = io::stdout();
    let mut sink = io::sink();
    let mut terminal = Terminal::new(CrosstermBackend::new(&mut stdout as &mut dyn Write))?;
    let result = event_loop(&mut terminal);

    // Ratatui's Drop prints cursor restoration errors to stderr, which may
    // itself be the disconnected tty. Handle the write while it is fallible.
    if let Err(error) = terminal.show_cursor() {
        *terminal.backend_mut() = CrosstermBackend::new(&mut sink);
        return result.and(Err(error));
    }
    result
}

fn event_loop(terminal: &mut Terminal<CrosstermBackend<impl Write>>) -> io::Result<()> {
    let mut app = App::new(SystemReader::default());
    let events = events::start();
    loop {
        terminal.draw(|frame| app.draw(frame))?;
        match events.recv().map_err(io::Error::other)? {
            Message::Input(Event::Key(key)) => app.key(key),
            Message::Tick => app.tick(),
            Message::Error(error) => return Err(error),
            _ => {}
        }
        if app.quit {
            return Ok(());
        }
    }
}
fn main() -> io::Result<ExitCode> {
    match run() {
        Ok(()) => Ok(ExitCode::SUCCESS),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::UnexpectedEof | io::ErrorKind::BrokenPipe
            ) || rustix::io::Errno::from_io_error(&error) == Some(rustix::io::Errno::IO) =>
        {
            Ok(ExitCode::from(TERMINAL_GONE))
        }
        Err(error) => Err(error),
    }
}
