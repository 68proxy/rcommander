//! rcommander: a Norton Commander style file manager for the terminal.

mod app;
mod dialog;
mod fs;
mod ops;
mod panel;
mod ui;

use std::path::PathBuf;
use std::time::Duration;

use ratatui::crossterm::event::{self, Event};

use app::App;

fn main() -> anyhow::Result<()> {
    // Optional first argument: the directory to start in.
    let start = match std::env::args_os().nth(1) {
        Some(arg) => PathBuf::from(arg),
        None => std::env::current_dir()?,
    };
    let start = start.canonicalize()?;

    let mut app = App::new(start);
    let mut terminal = ratatui::init();
    let result = run(&mut terminal, &mut app);
    ratatui::restore();
    result
}

fn run(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> anyhow::Result<()> {
    while !app.quit {
        terminal.draw(|frame| ui::draw(frame, app))?;
        // While a copy/move/delete runs, wake up often to show progress.
        let ready = app.job.is_none() || event::poll(Duration::from_millis(50))?;
        if ready && let Event::Key(key) = event::read()? {
            app.handle_key(key);
        }
        app.tick();
    }
    Ok(())
}
