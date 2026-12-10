//! Application state and keyboard handling.

use std::path::PathBuf;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::panel::Panel;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// Labels for the function-key bar at the bottom, F1..F10.
pub const FKEYS: [&str; 10] = [
    "Help", "Menu", "View", "Edit", "Copy", "RenMov", "Mkdir", "Delete", "PullDn", "Quit",
];

pub struct App {
    pub left: Panel,
    pub right: Panel,
    pub active: Side,
    /// One-line message shown above the key bar.
    pub status: String,
    pub quit: bool,
}

impl App {
    pub fn new(start: PathBuf) -> Self {
        App {
            left: Panel::new(start.clone()),
            right: Panel::new(start),
            active: Side::Left,
            status: String::new(),
            quit: false,
        }
    }

    pub fn active_panel(&mut self) -> &mut Panel {
        match self.active {
            Side::Left => &mut self.left,
            Side::Right => &mut self.right,
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.kind != KeyEventKind::Press {
            return;
        }
        self.status.clear();
        let page = 10;
        match key.code {
            KeyCode::F(10) => self.quit = true,
            KeyCode::Char('q') if key.modifiers.contains(KeyModifiers::CONTROL) => self.quit = true,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => self.quit = true,
            KeyCode::F(n @ 1..=9) => {
                self.status = format!("F{n} {} is not available yet", FKEYS[n as usize - 1]);
            }
            KeyCode::Tab | KeyCode::BackTab => {
                self.active = match self.active {
                    Side::Left => Side::Right,
                    Side::Right => Side::Left,
                }
            }
            KeyCode::Up => self.active_panel().move_by(-1),
            KeyCode::Down => self.active_panel().move_by(1),
            KeyCode::PageUp => self.active_panel().move_by(-page),
            KeyCode::PageDown => self.active_panel().move_by(page),
            KeyCode::Home => self.active_panel().move_to_start(),
            KeyCode::End => self.active_panel().move_to_end(),
            KeyCode::Enter => self.active_panel().enter(),
            KeyCode::Backspace => self.active_panel().go_up(),
            _ => {}
        }
        if let Some(err) = self.active_panel().error.clone() {
            self.status = err;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn tab_switches_panels() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App::new(tmp.path().to_path_buf());
        assert_eq!(app.active, Side::Left);
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.active, Side::Right);
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.active, Side::Left);
    }

    #[test]
    fn f10_quits() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App::new(tmp.path().to_path_buf());
        app.handle_key(press(KeyCode::F(10)));
        assert!(app.quit);
    }

    #[test]
    fn arrows_move_only_the_active_panel() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a"), "").unwrap();
        let mut app = App::new(tmp.path().to_path_buf());
        app.handle_key(press(KeyCode::Down));
        assert_eq!(app.left.cursor, 1);
        assert_eq!(app.right.cursor, 0);
    }

    #[test]
    fn placeholder_keys_show_a_message() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = App::new(tmp.path().to_path_buf());
        app.handle_key(press(KeyCode::F(5)));
        assert!(app.status.contains("Copy"));
        assert!(!app.quit);
    }
}
