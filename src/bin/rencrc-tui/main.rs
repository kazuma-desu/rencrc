mod app;
mod form;
mod queue;
mod view;

use app::App;
use crossterm::{
    cursor::Show,
    event::{
        self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEventKind,
        KeyModifiers,
    },
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{Terminal, backend::CrosstermBackend};
use std::{
    io::{self, stdout},
    path::PathBuf,
    process::ExitCode,
    time::Duration,
};

struct Screen;

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = execute!(stdout(), DisableBracketedPaste, Show, LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

fn main() -> io::Result<ExitCode> {
    #[cfg(unix)]
    {
        use signal_hook::{consts::SIGINT, consts::SIGTERM, flag};
        use std::sync::{Arc, atomic::AtomicUsize, atomic::Ordering};

        // Install before raw mode. Only the main thread performs cleanup.
        let status = Arc::new(AtomicUsize::new(0));
        flag::register_usize(SIGINT, Arc::clone(&status), 130)?;
        flag::register_usize(SIGTERM, Arc::clone(&status), 143)?;
        run(|| status.load(Ordering::Relaxed) != 0)?;
        Ok(ExitCode::from(status.load(Ordering::Relaxed) as u8))
    }
    #[cfg(not(unix))]
    {
        run(|| false)?;
        Ok(ExitCode::SUCCESS)
    }
}

fn run(interrupted: impl Fn() -> bool) -> io::Result<()> {
    let mut app = App::new(std::env::args_os().skip(1).map(PathBuf::from).collect());
    terminal::enable_raw_mode()?;
    // Restore before waiting for the worker, including on error or unwind.
    let _screen = Screen;
    execute!(stdout(), EnterAlternateScreen, EnableBracketedPaste)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout()))?;
    while !interrupted() {
        app.tick();
        let frame = terminal.draw(|f| app.draw(f))?;
        let drawn = (frame.area.width, frame.area.height);
        if app.busy() {
            if !event::poll(Duration::from_millis(40))? {
                continue;
            }
        } else {
            // Bound the idle wait for signals without redrawing the frame.
            #[cfg(unix)]
            while !event::poll(Duration::from_millis(100))? {
                if interrupted() {
                    return Ok(());
                }
            }
        }
        // Process already buffered input against one frame, not a sequence of
        // dialogs drawn after the keys were typed. A resize invalidates the batch.
        let mut batch = vec![event::read()?];
        while !interrupted() && event::poll(Duration::ZERO)? {
            batch.push(event::read()?);
        }
        if drawn != terminal::size()? || batch.iter().any(|e| matches!(e, Event::Resize(..))) {
            app.suspend();
        }
        for input in batch {
            if interrupted() {
                return Ok(());
            }
            match input {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    if key.modifiers.contains(KeyModifiers::CONTROL) {
                        if key.code == KeyCode::Char('c') {
                            return Ok(());
                        }
                    } else if app.key(key.code) {
                        return Ok(());
                    }
                }
                Event::Paste(text) => app.paste(&text),
                _ => {}
            }
        }
    }
    Ok(())
}
