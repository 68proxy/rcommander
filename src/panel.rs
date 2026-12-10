//! One of the two side-by-side file lists.

use std::path::{Path, PathBuf};

use crate::fs::{self, Entry};

pub struct Panel {
    /// Directory currently shown.
    pub dir: PathBuf,
    /// Lines shown, including ".." at the top when there is a parent.
    pub entries: Vec<Entry>,
    /// Index of the highlighted line.
    pub cursor: usize,
    /// Index of the first visible line (for scrolling).
    pub offset: usize,
    /// Last error from reading the directory, shown in the panel.
    pub error: Option<String>,
}

impl Panel {
    pub fn new(dir: PathBuf) -> Self {
        let mut panel = Panel {
            dir,
            entries: Vec::new(),
            cursor: 0,
            offset: 0,
            error: None,
        };
        panel.reload();
        panel
    }

    /// Re-reads the current directory, keeping the cursor on the same name
    /// if it is still there.
    pub fn reload(&mut self) {
        let selected = self.selected().map(|e| e.name.clone());
        self.load(selected.as_deref());
    }

    fn load(&mut self, select: Option<&str>) {
        let mut entries = Vec::new();
        if let Some(parent) = self.dir.parent() {
            entries.push(Entry {
                name: "..".into(),
                path: parent.to_path_buf(),
                is_dir: true,
                size: 0,
                modified: None,
            });
        }
        match fs::read_dir(&self.dir) {
            Ok(list) => {
                entries.extend(list);
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        self.entries = entries;
        self.cursor = select
            .and_then(|name| self.entries.iter().position(|e| e.name == name))
            .unwrap_or(0);
        self.offset = 0;
    }

    pub fn selected(&self) -> Option<&Entry> {
        self.entries.get(self.cursor)
    }

    pub fn move_by(&mut self, delta: isize) {
        if self.entries.is_empty() {
            return;
        }
        let last = self.entries.len() as isize - 1;
        self.cursor = (self.cursor as isize + delta).clamp(0, last) as usize;
    }

    pub fn move_to_start(&mut self) {
        self.cursor = 0;
    }

    pub fn move_to_end(&mut self) {
        self.cursor = self.entries.len().saturating_sub(1);
    }

    /// Enter pressed: open the highlighted directory (or go up for "..").
    /// Files are left alone for now; the viewer comes in a later step.
    pub fn enter(&mut self) {
        let Some(entry) = self.selected().cloned() else {
            return;
        };
        if !entry.is_dir {
            return;
        }
        if entry.name == ".." {
            self.go_up();
        } else {
            self.change_dir(entry.path, None);
        }
    }

    /// Backspace pressed: go to the parent directory and highlight the
    /// directory we came from.
    pub fn go_up(&mut self) {
        let Some(parent) = self.dir.parent().map(Path::to_path_buf) else {
            return;
        };
        let came_from = self
            .dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        self.change_dir(parent, came_from.as_deref());
    }

    fn change_dir(&mut self, dir: PathBuf, select: Option<&str>) {
        // Don't leave the old directory if the new one can't be read.
        if let Err(e) = std::fs::read_dir(&dir) {
            self.error = Some(format!("{}: {e}", dir.display()));
            return;
        }
        self.dir = dir;
        self.load(select);
    }

    /// Keeps the cursor visible in a list `height` lines tall.
    pub fn scroll_into_view(&mut self, height: usize) {
        if height == 0 {
            return;
        }
        if self.cursor < self.offset {
            self.offset = self.cursor;
        } else if self.cursor >= self.offset + height {
            self.offset = self.cursor + 1 - height;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("sub")).unwrap();
        std::fs::write(tmp.path().join("sub").join("inner.txt"), "x").unwrap();
        std::fs::write(tmp.path().join("file.txt"), "x").unwrap();
        tmp
    }

    #[test]
    fn lists_parent_then_dirs_then_files() {
        let tmp = sample();
        let panel = Panel::new(tmp.path().to_path_buf());
        let names: Vec<_> = panel.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["..", "sub", "file.txt"]);
    }

    #[test]
    fn enter_and_go_back_up() {
        let tmp = sample();
        let mut panel = Panel::new(tmp.path().to_path_buf());
        panel.move_by(1); // "sub"
        panel.enter();
        assert_eq!(panel.dir, tmp.path().join("sub"));
        assert_eq!(panel.entries[1].name, "inner.txt");

        panel.go_up();
        assert_eq!(panel.dir, tmp.path());
        assert_eq!(panel.selected().unwrap().name, "sub");
    }

    #[test]
    fn enter_on_dotdot_goes_up() {
        let tmp = sample();
        let mut panel = Panel::new(tmp.path().join("sub"));
        panel.move_to_start();
        panel.enter();
        assert_eq!(panel.dir, tmp.path());
    }

    #[test]
    fn enter_on_file_does_nothing() {
        let tmp = sample();
        let mut panel = Panel::new(tmp.path().to_path_buf());
        panel.move_to_end(); // "file.txt"
        panel.enter();
        assert_eq!(panel.dir, tmp.path());
    }

    #[test]
    fn cursor_stays_in_bounds() {
        let tmp = sample();
        let mut panel = Panel::new(tmp.path().to_path_buf());
        panel.move_by(-5);
        assert_eq!(panel.cursor, 0);
        panel.move_by(100);
        assert_eq!(panel.cursor, 2);
    }

    #[test]
    fn scrolling_follows_cursor() {
        let tmp = sample();
        let mut panel = Panel::new(tmp.path().to_path_buf());
        panel.move_to_end();
        panel.scroll_into_view(2);
        assert_eq!(panel.offset, 1);
        panel.move_to_start();
        panel.scroll_into_view(2);
        assert_eq!(panel.offset, 0);
    }
}
