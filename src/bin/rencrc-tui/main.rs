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
    time::Duration,
};

struct Screen;

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = execute!(stdout(), DisableBracketedPaste, Show, LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

fn main() -> io::Result<()> {
    let mut app = App::new(std::env::args_os().skip(1).map(PathBuf::from).collect());
    terminal::enable_raw_mode()?;
    // Restore before waiting for the worker, including on error or unwind.
    let _screen = Screen;
    execute!(stdout(), EnterAlternateScreen, EnableBracketedPaste)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout()))?;
    loop {
        app.tick();
        let frame = terminal.draw(|f| app.draw(f))?;
        let drawn = (frame.area.width, frame.area.height);
        if app.busy() && !event::poll(Duration::from_millis(40))? {
            continue;
        }
        // Process already buffered input against one frame, not a sequence of
        // dialogs drawn after the keys were typed. A resize invalidates the batch.
        let mut batch = vec![event::read()?];
        while event::poll(Duration::ZERO)? {
            batch.push(event::read()?);
        }
        if drawn != terminal::size()? || batch.iter().any(|e| matches!(e, Event::Resize(..))) {
            app.suspend();
        }
        for input in batch {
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
}
