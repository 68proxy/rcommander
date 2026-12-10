//! Pop-up dialogs: text input, yes/no questions and error lists.

use std::path::PathBuf;

use ratatui::crossterm::event::{KeyCode, KeyEvent};

/// A one-line text box with a cursor.
#[derive(Debug, Clone, Default)]
pub struct LineInput {
    pub text: String,
    /// Cursor position, counted in characters.
    pub cursor: usize,
}

impl LineInput {
    pub fn new(text: &str) -> Self {
        LineInput {
            text: text.to_string(),
            cursor: text.chars().count(),
        }
    }

    fn byte_index(&self, char_index: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_index)
            .map(|(i, _)| i)
            .unwrap_or(self.text.len())
    }

    /// Applies an editing key. Returns false if the key is not an edit.
    pub fn handle_key(&mut self, key: KeyEvent) -> bool {
        let len = self.text.chars().count();
        match key.code {
            KeyCode::Char(c) => {
                let i = self.byte_index(self.cursor);
                self.text.insert(i, c);
                self.cursor += 1;
            }
            KeyCode::Backspace if self.cursor > 0 => {
                self.cursor -= 1;
                let i = self.byte_index(self.cursor);
                self.text.remove(i);
            }
            KeyCode::Delete if self.cursor < len => {
                let i = self.byte_index(self.cursor);
                self.text.remove(i);
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(len),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = len,
            KeyCode::Backspace | KeyCode::Delete => {}
            _ => return false,
        }
        true
    }

    /// The part of the text that fits in `width` columns, and where the
    /// cursor is within it.
    pub fn visible(&self, width: usize) -> (String, usize) {
        let width = width.max(1);
        let start = (self.cursor + 1).saturating_sub(width);
        let shown: String = self.text.chars().skip(start).take(width).collect();
        (shown, self.cursor - start)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputAction {
    Copy,
    Move,
    Mkdir,
}

pub enum Dialog {
    /// Asks for a destination (copy/move) or a folder name (mkdir).
    Input {
        action: InputAction,
        title: String,
        prompt: String,
        input: LineInput,
        sources: Vec<PathBuf>,
    },
    /// "Delete these?" Enter or Y deletes, Esc or N cancels.
    ConfirmDelete {
        prompt: String,
        sources: Vec<PathBuf>,
    },
    /// Problems from the last operation.
    Errors { title: String, lines: Vec<String> },
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::KeyModifiers;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn editing() {
        let mut input = LineInput::new("abc");
        assert_eq!(input.cursor, 3);
        input.handle_key(key(KeyCode::Left));
        input.handle_key(key(KeyCode::Char('X')));
        assert_eq!(input.text, "abXc");
        input.handle_key(key(KeyCode::Backspace));
        assert_eq!(input.text, "abc");
        input.handle_key(key(KeyCode::Home));
        input.handle_key(key(KeyCode::Delete));
        assert_eq!(input.text, "bc");
        input.handle_key(key(KeyCode::End));
        input.handle_key(key(KeyCode::Char('ø')));
        assert_eq!(input.text, "bcø");
        input.handle_key(key(KeyCode::Backspace));
        assert_eq!(input.text, "bc");
        assert!(!input.handle_key(key(KeyCode::Enter)));
    }

    #[test]
    fn long_text_scrolls_to_cursor() {
        let input = LineInput::new("0123456789");
        let (shown, pos) = input.visible(5);
        assert_eq!(shown, "6789");
        assert_eq!(pos, 4);
    }
}
