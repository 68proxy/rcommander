//! File operations: copy, move and delete (run in a background thread with
//! progress), plus making a directory.
//!
//! The actual work is done by [`Engine`], which talks to the outside world
//! through the [`Reporter`] trait. In the program a [`Job`] runs the engine
//! on a thread and passes progress and questions over channels; the tests
//! drive the engine directly with a scripted reporter.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpKind {
    Copy,
    Move,
    Delete,
}

impl OpKind {
    pub fn verb(self) -> &'static str {
        match self {
            OpKind::Copy => "copy",
            OpKind::Move => "move",
            OpKind::Delete => "delete",
        }
    }

    pub fn past(self) -> &'static str {
        match self {
            OpKind::Copy => "Copied",
            OpKind::Move => "Moved",
            OpKind::Delete => "Deleted",
        }
    }

    pub fn ing(self) -> &'static str {
        match self {
            OpKind::Copy => "Copying",
            OpKind::Move => "Moving",
            OpKind::Delete => "Deleting",
        }
    }
}

/// What to do when the destination already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Overwrite,
    Skip,
    OverwriteAll,
    SkipAll,
    Cancel,
}

/// Work to be done. Copy and move carry (source, destination) pairs.
#[derive(Debug, Clone)]
pub enum Plan {
    Copy(Vec<(PathBuf, PathBuf)>),
    Move(Vec<(PathBuf, PathBuf)>),
    Delete(Vec<PathBuf>),
}

impl Plan {
    pub fn kind(&self) -> OpKind {
        match self {
            Plan::Copy(_) => OpKind::Copy,
            Plan::Move(_) => OpKind::Move,
            Plan::Delete(_) => OpKind::Delete,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    /// Name of the file being worked on.
    pub current: String,
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

#[derive(Debug, Clone)]
pub struct Outcome {
    pub kind: OpKind,
    pub progress: Progress,
    /// Readable messages, one per problem.
    pub errors: Vec<String>,
    pub cancelled: bool,
    /// Files counted in `progress.files_done` that were skipped or failed.
    pub not_done: u64,
}

pub trait Reporter {
    fn progress(&mut self, p: &Progress);
    fn ask_overwrite(&mut self, dest: &Path) -> Answer;
    fn cancelled(&self) -> bool;
}

/// Size of a file or a whole directory tree: (number of files, bytes).
/// Symlinks count as one file and are not followed.
pub fn measure(path: &Path) -> (u64, u64) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return (0, 0);
    };
    if !meta.is_dir() {
        return (1, meta.len());
    }
    let mut total = (0, 0);
    if let Ok(list) = fs::read_dir(path) {
        for item in list.flatten() {
            let (f, b) = measure(&item.path());
            total.0 += f;
            total.1 += b;
        }
    }
    total
}

/// Turns an I/O error into a short, plain explanation.
pub fn describe(e: &io::Error) -> String {
    use io::ErrorKind::*;
    match e.kind() {
        PermissionDenied => "permission denied".into(),
        NotFound => "it does not exist".into(),
        AlreadyExists => "it already exists".into(),
        StorageFull => "the disk is full".into(),
        ReadOnlyFilesystem => "the disk is read-only".into(),
        DirectoryNotEmpty => "the folder is not empty".into(),
        IsADirectory => "it is a folder".into(),
        NotADirectory => "a part of the path is not a folder".into(),
        _ => {
            let text = e.to_string();
            // Drop the "(os error 13)" style suffix.
            match text.find(" (os error") {
                Some(i) => text[..i].to_lowercase(),
                None => text.to_lowercase(),
            }
        }
    }
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Removes "." and ".." from a path without touching the disk.
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Works out where each source goes for a copy or move to `input`, typed
/// by the user. A relative `input` is taken from `base`, and `~` means the
/// home folder.
///
/// If `input` is an existing folder, the sources go inside it. Otherwise,
/// with a single source, `input` is the new name.
pub fn resolve_targets(
    kind: OpKind,
    sources: &[PathBuf],
    input: &str,
    base: &Path,
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("No destination was given".into());
    }
    let dest = normalize(&base.join(expand_tilde(input)));
    let pairs: Vec<(PathBuf, PathBuf)> = if dest.is_dir() {
        sources
            .iter()
            .map(|s| (s.clone(), dest.join(s.file_name().unwrap_or_default())))
            .collect()
    } else if sources.len() == 1 {
        vec![(sources[0].clone(), dest)]
    } else {
        return Err(format!(
            "Cannot {} {} items to '{}': it is not an existing folder",
            kind.verb(),
            sources.len(),
            dest.display()
        ));
    };
    for (src, dst) in &pairs {
        if src == dst {
            return Err(format!(
                "Cannot {} '{}' onto itself",
                kind.verb(),
                name_of(src)
            ));
        }
        if src.is_dir() && dst.starts_with(src) {
            return Err(format!(
                "Cannot {} the folder '{}' into itself",
                kind.verb(),
                name_of(src)
            ));
        }
    }
    Ok(pairs)
}

fn expand_tilde(input: &str) -> PathBuf {
    if (input == "~" || input.starts_with("~/"))
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(input.trim_start_matches('~').trim_start_matches('/'));
    }
    PathBuf::from(input)
}

/// Makes a new folder (and any missing parents) named `input`, relative
/// to `base`. Returns the new folder's path.
pub fn make_dir(input: &str, base: &Path) -> Result<PathBuf, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("No folder name was given".into());
    }
    let path = normalize(&base.join(expand_tilde(input)));
    if path.exists() {
        return Err(format!("Cannot make folder '{input}': it already exists"));
    }
    fs::create_dir_all(&path)
        .map_err(|e| format!("Cannot make folder '{input}': {}", describe(&e)))?;
    Ok(path)
}

pub struct Engine<'a> {
    reporter: &'a mut dyn Reporter,
    progress: Progress,
    errors: Vec<String>,
    /// Remembered "all"/"none" answer to the overwrite question.
    overwrite_all: Option<bool>,
    cancelled: bool,
    not_done: u64,
}

impl<'a> Engine<'a> {
    pub fn new(reporter: &'a mut dyn Reporter) -> Self {
        Engine {
            reporter,
            progress: Progress::default(),
            errors: Vec::new(),
            overwrite_all: None,
            cancelled: false,
            not_done: 0,
        }
    }

    pub fn run(mut self, plan: &Plan) -> Outcome {
        let sources: Vec<&PathBuf> = match plan {
            Plan::Copy(p) | Plan::Move(p) => p.iter().map(|(s, _)| s).collect(),
            Plan::Delete(p) => p.iter().collect(),
        };
        for s in sources {
            let (f, b) = measure(s);
            self.progress.files_total += f;
            self.progress.bytes_total += b;
        }
        self.report();

        match plan {
            Plan::Copy(pairs) => {
                for (s, d) in pairs {
                    if self.stop() {
                        break;
                    }
                    self.copy_item(s, d);
                }
            }
            Plan::Move(pairs) => {
                for (s, d) in pairs {
                    if self.stop() {
                        break;
                    }
                    self.move_item(s, d);
                }
            }
            Plan::Delete(paths) => {
                for p in paths {
                    if self.stop() {
                        break;
                    }
                    self.delete_item(p);
                }
            }
        }
        self.progress.current.clear();
        Outcome {
            kind: plan.kind(),
            progress: self.progress,
            errors: self.errors,
            cancelled: self.cancelled,
            not_done: self.not_done,
        }
    }

    fn stop(&mut self) -> bool {
        if self.reporter.cancelled() {
            self.cancelled = true;
        }
        self.cancelled
    }

    fn report(&mut self) {
        self.reporter.progress(&self.progress);
    }

    fn fail(&mut self, kind: OpKind, path: &Path, why: impl Into<String>) {
        self.errors.push(format!(
            "Cannot {} '{}': {}",
            kind.verb(),
            path.display(),
            why.into()
        ));
    }

    /// Counts a file or tree as handled, but not done (skipped or failed).
    fn pass_over(&mut self, path: &Path) {
        self.not_done += measure(path).0;
        self.advance(path);
    }

    /// Counts a file or tree as handled.
    fn advance(&mut self, path: &Path) {
        let (f, b) = measure(path);
        self.progress.files_done += f;
        self.progress.bytes_done += b;
        self.report();
    }

    fn decide_overwrite(&mut self, dest: &Path) -> Answer {
        match self.overwrite_all {
            Some(true) => return Answer::Overwrite,
            Some(false) => return Answer::Skip,
            None => {}
        }
        let answer = self.reporter.ask_overwrite(dest);
        match answer {
            Answer::OverwriteAll => {
                self.overwrite_all = Some(true);
                Answer::Overwrite
            }
            Answer::SkipAll => {
                self.overwrite_all = Some(false);
                Answer::Skip
            }
            Answer::Cancel => {
                self.cancelled = true;
                Answer::Cancel
            }
            a => a,
        }
    }

    /// Copies a file, symlink or whole folder. Returns true if everything
    /// was copied (nothing skipped, no errors, not cancelled).
    fn copy_item(&mut self, src: &Path, dst: &Path) -> bool {
        if self.stop() {
            return false;
        }
        let meta = match fs::symlink_metadata(src) {
            Ok(m) => m,
            Err(e) => {
                self.fail(OpKind::Copy, src, describe(&e));
                return false;
            }
        };
        let existing = fs::symlink_metadata(dst).ok();

        if meta.is_dir() {
            match existing {
                Some(m) if m.is_dir() => {} // copy into the existing folder
                Some(_) => {
                    self.fail(
                        OpKind::Copy,
                        src,
                        format!("a file named '{}' is in the way", dst.display()),
                    );
                    self.pass_over(src);
                    return false;
                }
                None => {
                    if let Err(e) = fs::create_dir(dst) {
                        self.fail(OpKind::Copy, src, describe(&e));
                        self.pass_over(src);
                        return false;
                    }
                }
            }
            let mut children: Vec<_> = match fs::read_dir(src) {
                Ok(list) => list.flatten().map(|e| e.file_name()).collect(),
                Err(e) => {
                    self.fail(OpKind::Copy, src, describe(&e));
                    return false;
                }
            };
            children.sort();
            let mut ok = true;
            for name in children {
                ok &= self.copy_item(&src.join(&name), &dst.join(&name));
                if self.cancelled {
                    return false;
                }
            }
            let _ = fs::set_permissions(dst, meta.permissions());
            return ok;
        }

        if let Some(m) = existing {
            if m.is_dir() {
                self.fail(
                    OpKind::Copy,
                    src,
                    format!("a folder named '{}' is in the way", dst.display()),
                );
                self.pass_over(src);
                return false;
            }
            match self.decide_overwrite(dst) {
                Answer::Overwrite => {
                    if m.file_type().is_symlink() {
                        let _ = fs::remove_file(dst);
                    }
                }
                Answer::Cancel => return false,
                _ => {
                    self.pass_over(src);
                    return false;
                }
            }
        }

        self.progress.current = name_of(src);
        self.report();
        let start = self.progress.bytes_done;
        let result = if meta.file_type().is_symlink() {
            copy_symlink(src, dst)
        } else {
            self.copy_file(src, dst, &meta)
        };
        if self.cancelled {
            let _ = fs::remove_file(dst);
            return false;
        }
        self.progress.files_done += 1;
        self.progress.bytes_done = start + meta.len();
        self.report();
        match result {
            Ok(()) => true,
            Err(e) => {
                let _ = fs::remove_file(dst);
                self.not_done += 1;
                self.fail(OpKind::Copy, src, describe(&e));
                false
            }
        }
    }

    /// Copies file contents in chunks so progress can be shown and the
    /// copy can be cancelled part-way.
    fn copy_file(&mut self, src: &Path, dst: &Path, meta: &fs::Metadata) -> io::Result<()> {
        let mut input = File::open(src)?;
        let mut output = File::create(dst)?;
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            output.write_all(&buf[..n])?;
            self.progress.bytes_done += n as u64;
            self.report();
            if self.stop() {
                return Ok(());
            }
        }
        output.set_permissions(meta.permissions())?;
        if let Ok(time) = meta.modified() {
            let _ = output.set_modified(time);
        }
        Ok(())
    }

    fn move_item(&mut self, src: &Path, dst: &Path) {
        let meta = match fs::symlink_metadata(src) {
            Ok(m) => m,
            Err(e) => {
                self.fail(OpKind::Move, src, describe(&e));
                return;
            }
        };
        self.progress.current = name_of(src);
        self.report();
        match fs::symlink_metadata(dst) {
            Err(_) => {
                // Fast path: a rename on the same disk.
                if fs::rename(src, dst).is_ok() {
                    self.advance(dst);
                    return;
                }
            }
            Ok(m) if !meta.is_dir() && !m.is_dir() => match self.decide_overwrite(dst) {
                Answer::Overwrite => {
                    if fs::rename(src, dst).is_ok() {
                        self.advance(dst);
                        return;
                    }
                    // Different disk: clear the way for the copy below.
                    if let Err(e) = fs::remove_file(dst) {
                        self.fail(OpKind::Move, src, describe(&e));
                        self.pass_over(src);
                        return;
                    }
                }
                Answer::Cancel => return,
                _ => {
                    self.pass_over(src);
                    return;
                }
            },
            Ok(_) => {} // folder onto folder (merge) or a mismatch; copy reports it
        }

        // Slow path (another disk, or merging folders): copy, then remove
        // the original, but only if every part was copied.
        if self.copy_item(src, dst) {
            let removed = if meta.is_dir() {
                fs::remove_dir_all(src)
            } else {
                fs::remove_file(src)
            };
            if let Err(e) = removed {
                self.fail(
                    OpKind::Move,
                    src,
                    format!(
                        "it was copied, but the original could not be removed: {}",
                        describe(&e)
                    ),
                );
            }
        }
    }

    /// Deletes a file or a folder with everything in it. Returns true if
    /// it is gone.
    fn delete_item(&mut self, path: &Path) -> bool {
        if self.stop() {
            return false;
        }
        let meta = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) => {
                self.fail(OpKind::Delete, path, describe(&e));
                return false;
            }
        };
        if meta.is_dir() {
            let children: Vec<_> = match fs::read_dir(path) {
                Ok(list) => list.flatten().map(|e| e.path()).collect(),
                Err(e) => {
                    self.fail(OpKind::Delete, path, describe(&e));
                    return false;
                }
            };
            let mut ok = true;
            for child in children {
                ok &= self.delete_item(&child);
                if self.cancelled {
                    return false;
                }
            }
            if ok && let Err(e) = fs::remove_dir(path) {
                self.fail(OpKind::Delete, path, describe(&e));
                return false;
            }
            return ok;
        }
        self.progress.current = name_of(path);
        let result = fs::remove_file(path);
        self.progress.files_done += 1;
        self.progress.bytes_done += meta.len();
        self.report();
        match result {
            Ok(()) => true,
            Err(e) => {
                self.not_done += 1;
                self.fail(OpKind::Delete, path, describe(&e));
                false
            }
        }
    }
}

#[cfg(unix)]
fn copy_symlink(src: &Path, dst: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(fs::read_link(src)?, dst)
}

#[cfg(not(unix))]
fn copy_symlink(src: &Path, dst: &Path) -> io::Result<()> {
    fs::copy(src, dst).map(|_| ())
}

/// Messages from the worker thread to the screen.
enum Msg {
    Progress(Progress),
    Ask(PathBuf),
    Finished(Outcome),
}

/// A copy, move or delete running in the background.
pub struct Job {
    pub kind: OpKind,
    pub progress: Progress,
    /// Set while the worker waits for an answer to "overwrite?".
    pub question: Option<PathBuf>,
    pub outcome: Option<Outcome>,
    rx: Receiver<Msg>,
    answer_tx: Sender<Answer>,
    cancel: Arc<AtomicBool>,
}

struct ThreadReporter {
    tx: Sender<Msg>,
    answer_rx: Receiver<Answer>,
    cancel: Arc<AtomicBool>,
    last_sent: Option<Instant>,
}

impl Reporter for ThreadReporter {
    fn progress(&mut self, p: &Progress) {
        // Don't flood the screen with updates.
        let now = Instant::now();
        if self
            .last_sent
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(30))
        {
            return;
        }
        self.last_sent = Some(now);
        let _ = self.tx.send(Msg::Progress(p.clone()));
    }

    fn ask_overwrite(&mut self, dest: &Path) -> Answer {
        if self.tx.send(Msg::Ask(dest.to_path_buf())).is_err() {
            return Answer::Cancel;
        }
        self.answer_rx.recv().unwrap_or(Answer::Cancel)
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

impl Job {
    pub fn start(plan: Plan) -> Job {
        let (tx, rx) = mpsc::channel();
        let (answer_tx, answer_rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let kind = plan.kind();
        let mut reporter = ThreadReporter {
            tx: tx.clone(),
            answer_rx,
            cancel: cancel.clone(),
            last_sent: None,
        };
        thread::spawn(move || {
            let outcome = Engine::new(&mut reporter).run(&plan);
            let _ = tx.send(Msg::Finished(outcome));
        });
        Job {
            kind,
            progress: Progress::default(),
            question: None,
            outcome: None,
            rx,
            answer_tx,
            cancel,
        }
    }

    /// Picks up news from the worker. Returns true once it has finished.
    pub fn poll(&mut self) -> bool {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Progress(p) => self.progress = p,
                Msg::Ask(path) => self.question = Some(path),
                Msg::Finished(o) => {
                    self.progress = o.progress.clone();
                    self.outcome = Some(o);
                }
            }
        }
        self.outcome.is_some()
    }

    pub fn answer(&mut self, answer: Answer) {
        if self.question.take().is_some() {
            let _ = self.answer_tx.send(answer);
        }
    }

    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.answer(Answer::Cancel);
    }

    /// Blocks until the worker is done (used by tests).
    #[cfg(test)]
    pub fn wait(&mut self) -> &Outcome {
        while !self.poll() {
            thread::sleep(Duration::from_millis(5));
        }
        self.outcome.as_ref().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives scripted answers to the overwrite question.
    #[derive(Default)]
    struct Script {
        answers: Vec<Answer>,
        asked: Vec<PathBuf>,
        cancel_after_reports: Option<usize>,
        reports: usize,
    }

    impl Reporter for Script {
        fn progress(&mut self, _p: &Progress) {
            self.reports += 1;
        }
        fn ask_overwrite(&mut self, dest: &Path) -> Answer {
            self.asked.push(dest.to_path_buf());
            if self.answers.is_empty() {
                Answer::Cancel
            } else {
                self.answers.remove(0)
            }
        }
        fn cancelled(&self) -> bool {
            self.cancel_after_reports.is_some_and(|n| self.reports >= n)
        }
    }

    fn run(plan: Plan, script: &mut Script) -> Outcome {
        Engine::new(script).run(&plan)
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn copies_a_file() {
        let t = tempfile::tempdir().unwrap();
        write(&t.path().join("a.txt"), "hello");
        let out = run(
            Plan::Copy(vec![(t.path().join("a.txt"), t.path().join("b.txt"))]),
            &mut Script::default(),
        );
        assert!(out.errors.is_empty());
        assert_eq!(read(&t.path().join("b.txt")), "hello");
        assert_eq!(read(&t.path().join("a.txt")), "hello");
        assert_eq!(out.progress.files_done, 1);
        assert_eq!(out.progress.bytes_done, 5);
        assert_eq!(out.progress.bytes_total, 5);
    }

    #[test]
    fn copies_a_folder_tree() {
        let t = tempfile::tempdir().unwrap();
        write(&t.path().join("src/one.txt"), "1");
        write(&t.path().join("src/deep/two.txt"), "22");
        fs::create_dir(t.path().join("src/empty")).unwrap();
        let out = run(
            Plan::Copy(vec![(t.path().join("src"), t.path().join("dst"))]),
            &mut Script::default(),
        );
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!(read(&t.path().join("dst/one.txt")), "1");
        assert_eq!(read(&t.path().join("dst/deep/two.txt")), "22");
        assert!(t.path().join("dst/empty").is_dir());
        assert_eq!(out.progress.files_done, 2);
        assert_eq!(out.progress.bytes_done, 3);
    }

    #[cfg(unix)]
    #[test]
    fn copies_symlinks_as_links() {
        let t = tempfile::tempdir().unwrap();
        write(&t.path().join("src/real.txt"), "x");
        std::os::unix::fs::symlink("real.txt", t.path().join("src/link")).unwrap();
        run(
            Plan::Copy(vec![(t.path().join("src"), t.path().join("dst"))]),
            &mut Script::default(),
        );
        let link = t.path().join("dst/link");
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_link(&link).unwrap(), PathBuf::from("real.txt"));
    }

    #[test]
    fn asks_before_overwriting() {
        let t = tempfile::tempdir().unwrap();
        write(&t.path().join("a/x"), "new");
        write(&t.path().join("a/y"), "new");
        write(&t.path().join("b/x"), "old");
        write(&t.path().join("b/y"), "old");
        let pairs = vec![
            (t.path().join("a/x"), t.path().join("b/x")),
            (t.path().join("a/y"), t.path().join("b/y")),
        ];

        let mut script = Script {
            answers: vec![Answer::Skip, Answer::Overwrite],
            ..Default::default()
        };
        let out = run(Plan::Copy(pairs.clone()), &mut script);
        assert_eq!(script.asked.len(), 2);
        assert_eq!(read(&t.path().join("b/x")), "old");
        assert_eq!(read(&t.path().join("b/y")), "new");
        assert!(out.errors.is_empty());
        assert_eq!(out.progress.files_done, 2);
        assert_eq!(out.not_done, 1);
    }

    #[test]
    fn overwrite_all_asks_only_once() {
        let t = tempfile::tempdir().unwrap();
        for n in ["x", "y", "z"] {
            write(&t.path().join("a").join(n), "new");
            write(&t.path().join("b").join(n), "old");
        }
        let mut script = Script {
            answers: vec![Answer::OverwriteAll],
            ..Default::default()
        };
        run(
            Plan::Copy(vec![(t.path().join("a"), t.path().join("b"))]),
            &mut script,
        );
        assert_eq!(script.asked.len(), 1);
        for n in ["x", "y", "z"] {
            assert_eq!(read(&t.path().join("b").join(n)), "new");
        }
    }

    #[test]
    fn cancel_on_question_stops_everything() {
        let t = tempfile::tempdir().unwrap();
        write(&t.path().join("a/1"), "new");
        write(&t.path().join("a/2"), "new");
        write(&t.path().join("b/1"), "old");
        let mut script = Script::default(); // answers Cancel
        let out = run(
            Plan::Copy(vec![(t.path().join("a"), t.path().join("b"))]),
            &mut script,
        );
        assert!(out.cancelled);
        assert_eq!(read(&t.path().join("b/1")), "old");
        assert!(!t.path().join("b/2").exists());
    }

    #[test]
    fn cancel_mid_file_removes_the_partial_copy() {
        let t = tempfile::tempdir().unwrap();
        let big = vec![7u8; 3 << 20]; // 3 MB = three chunks
        fs::write(t.path().join("big"), &big).unwrap();
        let mut script = Script {
            cancel_after_reports: Some(3),
            ..Default::default()
        };
        let out = run(
            Plan::Copy(vec![(t.path().join("big"), t.path().join("copy"))]),
            &mut script,
        );
        assert!(out.cancelled);
        assert!(!t.path().join("copy").exists());
    }

    #[test]
    fn copy_error_is_reported_and_others_continue() {
        let t = tempfile::tempdir().unwrap();
        write(&t.path().join("ok.txt"), "x");
        let out = run(
            Plan::Copy(vec![
                (t.path().join("missing.txt"), t.path().join("d1")),
                (t.path().join("ok.txt"), t.path().join("d2")),
            ]),
            &mut Script::default(),
        );
        assert_eq!(out.errors.len(), 1);
        assert!(out.errors[0].contains("missing.txt"));
        assert!(out.errors[0].contains("does not exist"));
        assert!(t.path().join("d2").exists());
    }

    #[test]
    fn moves_and_renames() {
        let t = tempfile::tempdir().unwrap();
        write(&t.path().join("a.txt"), "x");
        write(&t.path().join("dir/inner"), "y");
        let out = run(
            Plan::Move(vec![
                (t.path().join("a.txt"), t.path().join("b.txt")),
                (t.path().join("dir"), t.path().join("moved")),
            ]),
            &mut Script::default(),
        );
        assert!(out.errors.is_empty());
        assert!(!t.path().join("a.txt").exists());
        assert_eq!(read(&t.path().join("b.txt")), "x");
        assert!(!t.path().join("dir").exists());
        assert_eq!(read(&t.path().join("moved/inner")), "y");
        assert_eq!(out.progress.files_done, 2);
    }

    #[test]
    fn move_merges_into_existing_folder() {
        let t = tempfile::tempdir().unwrap();
        write(&t.path().join("a/sub/new.txt"), "n");
        write(&t.path().join("b/sub/old.txt"), "o");
        let out = run(
            Plan::Move(vec![(t.path().join("a/sub"), t.path().join("b/sub"))]),
            &mut Script::default(),
        );
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert!(!t.path().join("a/sub").exists());
        assert!(t.path().join("b/sub/new.txt").exists());
        assert!(t.path().join("b/sub/old.txt").exists());
    }

    #[test]
    fn skipped_move_keeps_the_original() {
        let t = tempfile::tempdir().unwrap();
        write(&t.path().join("a/x"), "new");
        write(&t.path().join("b/x"), "old");
        let mut script = Script {
            answers: vec![Answer::Skip],
            ..Default::default()
        };
        run(
            Plan::Move(vec![(t.path().join("a/x"), t.path().join("b/x"))]),
            &mut script,
        );
        assert_eq!(read(&t.path().join("a/x")), "new");
        assert_eq!(read(&t.path().join("b/x")), "old");
    }

    #[test]
    fn deletes_files_and_folders() {
        let t = tempfile::tempdir().unwrap();
        write(&t.path().join("f.txt"), "x");
        write(&t.path().join("d/e/g.txt"), "y");
        let out = run(
            Plan::Delete(vec![t.path().join("f.txt"), t.path().join("d")]),
            &mut Script::default(),
        );
        assert!(out.errors.is_empty());
        assert!(!t.path().join("f.txt").exists());
        assert!(!t.path().join("d").exists());
        assert_eq!(out.progress.files_done, 2);
    }

    #[cfg(unix)]
    #[test]
    fn delete_does_not_follow_symlinks() {
        let t = tempfile::tempdir().unwrap();
        write(&t.path().join("keep/important.txt"), "x");
        std::os::unix::fs::symlink(t.path().join("keep"), t.path().join("link")).unwrap();
        run(
            Plan::Delete(vec![t.path().join("link")]),
            &mut Script::default(),
        );
        assert!(!t.path().join("link").exists());
        assert!(t.path().join("keep/important.txt").exists());
    }

    #[test]
    fn targets_inside_an_existing_folder() {
        let t = tempfile::tempdir().unwrap();
        write(&t.path().join("a.txt"), "x");
        fs::create_dir(t.path().join("dest")).unwrap();
        let src = vec![t.path().join("a.txt")];
        let pairs = resolve_targets(OpKind::Copy, &src, "dest", t.path()).unwrap();
        assert_eq!(pairs[0].1, t.path().join("dest/a.txt"));

        let pairs = resolve_targets(OpKind::Move, &src, "renamed.txt", t.path()).unwrap();
        assert_eq!(pairs[0].1, t.path().join("renamed.txt"));

        let abs = t.path().join("dest").display().to_string();
        let pairs = resolve_targets(OpKind::Copy, &src, &abs, Path::new("/")).unwrap();
        assert_eq!(pairs[0].1, t.path().join("dest/a.txt"));
    }

    #[test]
    fn refuses_bad_targets() {
        let t = tempfile::tempdir().unwrap();
        write(&t.path().join("a.txt"), "x");
        write(&t.path().join("b.txt"), "x");
        fs::create_dir(t.path().join("dir")).unwrap();
        let two = vec![t.path().join("a.txt"), t.path().join("b.txt")];
        assert!(resolve_targets(OpKind::Copy, &two, "nowhere", t.path()).is_err());
        assert!(resolve_targets(OpKind::Copy, &two, "  ", t.path()).is_err());

        let file = vec![t.path().join("a.txt")];
        let err = resolve_targets(OpKind::Copy, &file, ".", t.path()).unwrap_err();
        assert!(err.contains("onto itself"), "{err}");

        let dir = vec![t.path().join("dir")];
        let err = resolve_targets(OpKind::Copy, &dir, "dir/inside", t.path()).unwrap_err();
        assert!(err.contains("into itself"), "{err}");
    }

    #[test]
    fn makes_folders() {
        let t = tempfile::tempdir().unwrap();
        let made = make_dir("new/nested", t.path()).unwrap();
        assert!(made.is_dir());
        assert_eq!(made, t.path().join("new/nested"));
        let err = make_dir("new", t.path()).unwrap_err();
        assert!(err.contains("already exists"));
        assert!(make_dir("", t.path()).is_err());
    }

    #[test]
    fn errors_read_plainly() {
        let e = io::Error::from(io::ErrorKind::PermissionDenied);
        assert_eq!(describe(&e), "permission denied");
        let e = io::Error::from_raw_os_error(2);
        assert_eq!(describe(&e), "it does not exist");
    }

    #[test]
    fn background_job_reports_and_answers() {
        let t = tempfile::tempdir().unwrap();
        write(&t.path().join("a/x"), "new");
        write(&t.path().join("b/x"), "old");
        let mut job = Job::start(Plan::Copy(vec![(
            t.path().join("a/x"),
            t.path().join("b/x"),
        )]));
        while job.question.is_none() {
            assert!(!job.poll(), "job finished without asking");
            thread::sleep(Duration::from_millis(5));
        }
        job.answer(Answer::Overwrite);
        let out = job.wait();
        assert!(out.errors.is_empty());
        assert_eq!(read(&t.path().join("b/x")), "new");
    }
}
