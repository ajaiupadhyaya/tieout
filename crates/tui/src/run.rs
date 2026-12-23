//! The event loop, and putting the terminal back whatever happens.

use std::io;
use std::time::Duration;

use ratatui::crossterm::cursor::Show;
use ratatui::crossterm::event::{self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event};
use ratatui::crossterm::execute;

use crate::app::App;

struct Restore;
impl Drop for Restore {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), Show, DisableMouseCapture, DisableBracketedPaste);
        ratatui::restore();
    }
}

/// Runs the app until it is closed.
pub fn run(mut app: App) -> io::Result<()> {
    // A panic restores the terminal first, so that its message can be read.
    let hook = std::panic::take_hook();
    let main = std::thread::current().id();
    std::panic::set_hook(Box::new(move |info| {
        // Lookups run on their own threads and report their failures in the app.
        if std::thread::current().id() == main {
            let _ = execute!(io::stdout(), Show, DisableMouseCapture, DisableBracketedPaste);
            ratatui::restore();
            hook(info);
        }
    }));
    let _restore = Restore;
    // Closed from outside: put the terminal back, then end the way the signal asks.
    let mut signals = signal_hook::iterator::Signals::new([signal_hook::consts::SIGTERM, signal_hook::consts::SIGHUP])?;
    std::thread::spawn(move || {
        for s in signals.forever() {
            drop(Restore);
            let _ = signal_hook::low_level::emulate_default_handler(s);
        }
    });
    ratatui::crossterm::terminal::enable_raw_mode()?;
    execute!(io::stdout(), ratatui::crossterm::terminal::EnterAlternateScreen, EnableMouseCapture, EnableBracketedPaste)?;
    let mut term = ratatui::Terminal::new(ratatui::backend::CrosstermBackend::new(io::BufWriter::with_capacity(1 << 16, io::stdout())))?;

    while !app.finished() {
        term.draw(|f| app.draw(f))?;
        let wait = match () {
            _ if app.animating() => Duration::from_millis(16),
            _ if app.waiting() => Duration::from_millis(50),
            _ => Duration::from_secs(3600),
        };
        // Take everything that has queued up before drawing again, so that a held key
        // never outruns the screen.
        let mut more = event::poll(wait)?;
        while more && !app.finished() {
            match event::read()? {
                Event::Key(k) => app.on_key(k),
                Event::Mouse(m) => app.on_mouse(m),
                Event::Paste(t) => app.on_paste(&t),
                _ => {}
            }
            more = event::poll(Duration::ZERO)?;
        }
        app.poll();
    }
    Ok(())
}
