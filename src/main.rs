//! rcommander: a Norton Commander style file manager for the terminal.

mod app;
mod fs;
mod panel;
mod ui;

use std::path::PathBuf;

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
        if let Event::Key(key) = event::read()? {
            app.handle_key(key);
        }
    }
    Ok(())
}
