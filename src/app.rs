//! Application state and keyboard handling.

use std::path::PathBuf;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::dialog::{Dialog, InputAction, LineInput};
use crate::fs::human_size;
use crate::ops::{self, Answer, Job, Plan};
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
    /// Open pop-up, if any. It gets the keys before the panels.
    pub dialog: Option<Dialog>,
    /// Copy/move/delete running in the background.
    pub job: Option<Job>,
}

impl App {
    pub fn new(start: PathBuf) -> Self {
        App {
            left: Panel::new(start.clone()),
            right: Panel::new(start),
            active: Side::Left,
            status: String::new(),
            quit: false,
            dialog: None,
            job: None,
        }
    }

    pub fn active_panel(&mut self) -> &mut Panel {
        match self.active {
            Side::Left => &mut self.left,
            Side::Right => &mut self.right,
        }
    }

    fn other_panel(&self) -> &Panel {
        match self.active {
            Side::Left => &self.right,
            Side::Right => &self.left,
        }
    }

    fn reload_panels(&mut self) {
        self.left.reload();
        self.right.reload();
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.kind != KeyEventKind::Press {
            return;
        }
        if self.job.is_some() {
            self.job_key(key);
            return;
        }
        if self.dialog.is_some() {
            self.dialog_key(key);
            return;
        }
        self.status.clear();
        let page = 10;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::F(10) => self.quit = true,
            KeyCode::Char('q') | KeyCode::Char('c') if ctrl => self.quit = true,
            KeyCode::F(5) => self.start_copy_or_move(InputAction::Copy),
            KeyCode::F(6) => self.start_copy_or_move(InputAction::Move),
            KeyCode::F(7) => {
                self.dialog = Some(Dialog::Input {
                    action: InputAction::Mkdir,
                    title: "Make folder".into(),
                    prompt: "Name of the new folder:".into(),
                    input: LineInput::default(),
                    sources: Vec::new(),
                })
            }
            KeyCode::F(8) | KeyCode::Delete => self.start_delete(),
            KeyCode::F(n @ 1..=9) => {
                self.status = format!("F{n} {} is not available yet", FKEYS[n as usize - 1]);
            }
            KeyCode::Tab | KeyCode::BackTab => {
                self.active = match self.active {
                    Side::Left => Side::Right,
                    Side::Right => Side::Left,
                }
            }
            KeyCode::Insert | KeyCode::Char(' ') => self.active_panel().toggle_mark(),
            KeyCode::Char('+') => self.active_panel().mark_all_files(),
            KeyCode::Char('-') => self.active_panel().unmark_all(),
            KeyCode::Char('*') => self.active_panel().invert_marks(),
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

    /// "a.txt" for one item, "3 items" for several.
    fn describe_targets(sources: &[PathBuf]) -> String {
        match sources {
            [one] => format!(
                "'{}'",
                one.file_name().unwrap_or_default().to_string_lossy()
            ),
            many => format!("{} items", many.len()),
        }
    }

    fn start_copy_or_move(&mut self, action: InputAction) {
        let sources: Vec<PathBuf> = self
            .active_panel()
            .targets()
            .into_iter()
            .map(|e| e.path)
            .collect();
        if sources.is_empty() {
            self.status = "Nothing to work on: highlight or mark files first".into();
            return;
        }
        let (title, verb) = match action {
            InputAction::Copy => ("Copy", "Copy"),
            _ => ("Rename / move", "Move"),
        };
        let dest = self.other_panel().dir.display().to_string();
        self.dialog = Some(Dialog::Input {
            action,
            title: title.into(),
            prompt: format!("{verb} {} to:", Self::describe_targets(&sources)),
            input: LineInput::new(&dest),
            sources,
        });
    }

    fn start_delete(&mut self) {
        let sources: Vec<PathBuf> = self
            .active_panel()
            .targets()
            .into_iter()
            .map(|e| e.path)
            .collect();
        if sources.is_empty() {
            self.status = "Nothing to delete: highlight or mark files first".into();
            return;
        }
        self.dialog = Some(Dialog::ConfirmDelete {
            prompt: format!("Delete {}?", Self::describe_targets(&sources)),
            sources,
        });
    }

    fn dialog_key(&mut self, key: KeyEvent) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        match dialog {
            Dialog::Input {
                action,
                title,
                prompt,
                mut input,
                sources,
            } => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => self.finish_input(action, &input.text, sources),
                _ => {
                    input.handle_key(key);
                    self.dialog = Some(Dialog::Input {
                        action,
                        title,
                        prompt,
                        input,
                        sources,
                    });
                }
            },
            Dialog::ConfirmDelete { prompt, sources } => match key.code {
                KeyCode::Enter | KeyCode::Char('y') | KeyCode::Char('Y') => {
                    self.job = Some(Job::start(Plan::Delete(sources)));
                }
                KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {}
                _ => self.dialog = Some(Dialog::ConfirmDelete { prompt, sources }),
            },
            Dialog::Errors { title, lines } => match key.code {
                KeyCode::Enter | KeyCode::Esc => {}
                _ => self.dialog = Some(Dialog::Errors { title, lines }),
            },
        }
    }

    fn finish_input(&mut self, action: InputAction, text: &str, sources: Vec<PathBuf>) {
        let base = self.active_panel().dir.clone();
        let kind = match action {
            InputAction::Mkdir => {
                match ops::make_dir(text, &base) {
                    Ok(path) => {
                        // Highlight the new folder if it is right here.
                        let name = path
                            .strip_prefix(&base)
                            .ok()
                            .and_then(|rest| rest.components().next())
                            .map(|c| c.as_os_str().to_string_lossy().into_owned());
                        self.reload_panels();
                        if let Some(name) = name {
                            self.active_panel().reload_and_select(&name);
                        }
                        self.status = format!("Made folder '{}'", text.trim());
                    }
                    Err(msg) => self.show_errors("Make folder", vec![msg]),
                }
                return;
            }
            InputAction::Copy => ops::OpKind::Copy,
            InputAction::Move => ops::OpKind::Move,
        };
        match ops::resolve_targets(kind, &sources, text, &base) {
            Ok(pairs) => {
                let plan = match kind {
                    ops::OpKind::Copy => Plan::Copy(pairs),
                    _ => Plan::Move(pairs),
                };
                self.job = Some(Job::start(plan));
            }
            Err(msg) => self.show_errors(
                if kind == ops::OpKind::Copy {
                    "Copy"
                } else {
                    "Move"
                },
                vec![msg],
            ),
        }
    }

    fn show_errors(&mut self, title: &str, lines: Vec<String>) {
        self.dialog = Some(Dialog::Errors {
            title: title.into(),
            lines,
        });
    }

    fn job_key(&mut self, key: KeyEvent) {
        let Some(job) = self.job.as_mut() else {
            return;
        };
        if job.question.is_some() {
            let answer = match key.code {
                KeyCode::Char('o') | KeyCode::Char('O') | KeyCode::Enter => Answer::Overwrite,
                KeyCode::Char('s') | KeyCode::Char('S') => Answer::Skip,
                KeyCode::Char('a') | KeyCode::Char('A') => Answer::OverwriteAll,
                KeyCode::Char('n') | KeyCode::Char('N') => Answer::SkipAll,
                KeyCode::Esc => Answer::Cancel,
                _ => return,
            };
            job.answer(answer);
        } else if key.code == KeyCode::Esc {
            job.cancel();
        }
    }

    /// Called regularly by the main loop: picks up progress from a
    /// running job and tidies up when it is done.
    pub fn tick(&mut self) {
        let Some(job) = self.job.as_mut() else {
            return;
        };
        if !job.poll() {
            return;
        }
        let outcome = job.outcome.take().expect("finished job has an outcome");
        self.job = None;
        self.active_panel().unmark_all();
        self.reload_panels();
        let p = &outcome.progress;
        let done = p.files_done.saturating_sub(outcome.not_done);
        let mut summary = format!(
            "{} {done} of {} files ({})",
            outcome.kind.past(),
            p.files_total,
            human_size(p.bytes_done)
        );
        if outcome.not_done > 0 {
            summary += &format!(", {} skipped or failed", outcome.not_done);
        }
        self.status = if outcome.cancelled {
            format!("Cancelled. {summary}")
        } else {
            summary
        };
        if !outcome.errors.is_empty() {
            let title = format!("{} finished with problems", outcome.kind.ing());
            self.show_errors(&title, outcome.errors);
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
        app.handle_key(press(KeyCode::F(3)));
        assert!(app.status.contains("View"));
        assert!(!app.quit);
    }

    fn typed(app: &mut App, text: &str) {
        for c in text.chars() {
            app.handle_key(press(KeyCode::Char(c)));
        }
    }

    /// Clears the text box of the open input dialog.
    fn clear_input(app: &mut App) {
        if let Some(Dialog::Input { input, .. }) = &mut app.dialog {
            *input = LineInput::default();
        }
    }

    fn finish_job(app: &mut App) {
        for _ in 0..2000 {
            app.tick();
            if app.job.is_none() {
                return;
            }
            if app.job.as_ref().unwrap().question.is_some() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("job did not finish");
    }

    /// Left panel on folder "a" (with two files), right panel on empty "b".
    fn two_dirs() -> (tempfile::TempDir, App) {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        std::fs::write(a.join("one.txt"), "1").unwrap();
        std::fs::write(a.join("two.txt"), "22").unwrap();
        let mut app = App::new(a);
        app.right = Panel::new(b);
        (tmp, app)
    }

    #[test]
    fn f5_copies_highlighted_file_to_other_panel() {
        let (tmp, mut app) = two_dirs();
        app.handle_key(press(KeyCode::Down)); // one.txt
        app.handle_key(press(KeyCode::F(5)));
        assert!(matches!(app.dialog, Some(Dialog::Input { .. })));
        app.handle_key(press(KeyCode::Enter));
        assert!(app.dialog.is_none());
        finish_job(&mut app);
        assert!(tmp.path().join("b/one.txt").exists());
        assert!(tmp.path().join("a/one.txt").exists());
        assert!(app.right.entries.iter().any(|e| e.name == "one.txt"));
        assert!(app.status.contains("Copied 1 of 1"), "{}", app.status);
    }

    #[test]
    fn marked_files_are_copied_together_and_unmarked() {
        let (tmp, mut app) = two_dirs();
        app.handle_key(press(KeyCode::Char('+')));
        assert_eq!(app.left.marked.len(), 2);
        app.handle_key(press(KeyCode::F(5)));
        app.handle_key(press(KeyCode::Enter));
        finish_job(&mut app);
        assert!(tmp.path().join("b/one.txt").exists());
        assert!(tmp.path().join("b/two.txt").exists());
        assert!(app.left.marked.is_empty());
    }

    #[test]
    fn esc_closes_a_dialog_without_doing_anything() {
        let (tmp, mut app) = two_dirs();
        app.handle_key(press(KeyCode::Down));
        app.handle_key(press(KeyCode::F(5)));
        app.handle_key(press(KeyCode::Esc));
        assert!(app.dialog.is_none());
        assert!(app.job.is_none());
        assert!(!tmp.path().join("b/one.txt").exists());
    }

    #[test]
    fn f6_renames_in_place() {
        let (tmp, mut app) = two_dirs();
        app.handle_key(press(KeyCode::Down)); // one.txt
        app.handle_key(press(KeyCode::F(6)));
        clear_input(&mut app);
        typed(&mut app, "uno.txt");
        app.handle_key(press(KeyCode::Enter));
        finish_job(&mut app);
        assert!(!tmp.path().join("a/one.txt").exists());
        assert!(tmp.path().join("a/uno.txt").exists());
    }

    #[test]
    fn overwrite_question_is_answered_with_keys() {
        let (tmp, mut app) = two_dirs();
        std::fs::write(tmp.path().join("b/one.txt"), "old").unwrap();
        app.handle_key(press(KeyCode::Down)); // one.txt
        app.handle_key(press(KeyCode::F(5)));
        app.handle_key(press(KeyCode::Enter));
        finish_job(&mut app);
        assert!(app.job.as_ref().unwrap().question.is_some());
        app.handle_key(press(KeyCode::Char('s'))); // skip
        finish_job(&mut app);
        assert!(app.job.is_none());
        let text = std::fs::read_to_string(tmp.path().join("b/one.txt")).unwrap();
        assert_eq!(text, "old");
        assert!(app.status.contains("Copied 0 of 1"), "{}", app.status);
        assert!(app.status.contains("1 skipped"), "{}", app.status);
    }

    #[test]
    fn f7_makes_a_folder_and_highlights_it() {
        let (tmp, mut app) = two_dirs();
        app.handle_key(press(KeyCode::F(7)));
        typed(&mut app, "new folder");
        app.handle_key(press(KeyCode::Enter));
        assert!(tmp.path().join("a/new folder").is_dir());
        assert_eq!(app.left.selected().unwrap().name, "new folder");
    }

    #[test]
    fn f8_asks_then_deletes() {
        let (tmp, mut app) = two_dirs();
        app.handle_key(press(KeyCode::Down)); // one.txt
        app.handle_key(press(KeyCode::F(8)));
        assert!(matches!(app.dialog, Some(Dialog::ConfirmDelete { .. })));
        app.handle_key(press(KeyCode::Char('n')));
        assert!(app.dialog.is_none());
        assert!(tmp.path().join("a/one.txt").exists());

        app.handle_key(press(KeyCode::F(8)));
        app.handle_key(press(KeyCode::Enter));
        finish_job(&mut app);
        assert!(!tmp.path().join("a/one.txt").exists());
        assert!(tmp.path().join("a/two.txt").exists());
    }

    #[test]
    fn nothing_selected_gives_a_message() {
        let (_tmp, mut app) = two_dirs();
        // Cursor is on "..".
        app.handle_key(press(KeyCode::F(8)));
        assert!(app.dialog.is_none());
        assert!(app.status.contains("Nothing"));
    }

    #[test]
    fn bad_destination_shows_an_error_dialog() {
        let (_tmp, mut app) = two_dirs();
        app.handle_key(press(KeyCode::Char('+')));
        app.handle_key(press(KeyCode::F(5)));
        clear_input(&mut app);
        typed(&mut app, "/no/such/folder");
        app.handle_key(press(KeyCode::Enter));
        let Some(Dialog::Errors { lines, .. }) = &app.dialog else {
            panic!("expected an error dialog");
        };
        assert!(lines[0].contains("not an existing folder"));
        app.handle_key(press(KeyCode::Enter));
        assert!(app.dialog.is_none());
    }
}
