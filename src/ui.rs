//! Drawing the screen: two panels, a status line and the F-key bar.

use chrono_free::format_time;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Gauge, Paragraph, Wrap},
};

use crate::app::{App, FKEYS, Side};
use crate::dialog::Dialog;
use crate::fs::human_size;
use crate::ops::Job;
use crate::panel::Panel;

const BG: Color = Color::Blue;
const FG: Color = Color::Cyan;
const DIR_FG: Color = Color::White;
const CURSOR_BG: Color = Color::Cyan;
const CURSOR_FG: Color = Color::Black;
const MARK_FG: Color = Color::Yellow;
const DIALOG_BG: Color = Color::Gray;
const DIALOG_FG: Color = Color::Black;
const WARN_BG: Color = Color::Red;
const WARN_FG: Color = Color::White;

pub fn draw(frame: &mut Frame, app: &mut App) {
    let [panels, status, keys] = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(panels);

    let active = app.active;
    draw_panel(frame, left, &mut app.left, active == Side::Left);
    draw_panel(frame, right, &mut app.right, active == Side::Right);

    frame.render_widget(Paragraph::new(app.status.as_str()), status);
    draw_keybar(frame, keys);

    if let Some(dialog) = &app.dialog {
        draw_dialog(frame, dialog);
    }
    if let Some(job) = &app.job {
        draw_job(frame, job);
    }
}

fn draw_panel(frame: &mut Frame, area: Rect, panel: &mut Panel, active: bool) {
    let base = Style::default().bg(BG).fg(FG);
    let title_style = if active {
        Style::default().bg(CURSOR_BG).fg(CURSOR_FG)
    } else {
        base
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .style(base)
        .title(
            Line::from(Span::styled(
                format!(" {} ", panel.dir.display()),
                title_style,
            ))
            .centered(),
        );
    let block = if panel.marked.is_empty() {
        block
    } else {
        let (count, bytes) = panel.marked_summary();
        let noun = if count == 1 { "item" } else { "items" };
        block.title_bottom(
            Line::from(Span::styled(
                format!(" {count} marked {noun}, {} ", size_words(bytes)),
                base.fg(MARK_FG).add_modifier(Modifier::BOLD),
            ))
            .centered(),
        )
    };
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let height = inner.height as usize;
    panel.scroll_into_view(height);

    let width = inner.width as usize;
    // Right-hand columns: size (8) + space + date (16).
    let info_width = 25;
    let name_width = width.saturating_sub(info_width + 1);

    let lines: Vec<Line> = panel
        .entries
        .iter()
        .enumerate()
        .skip(panel.offset)
        .take(height)
        .map(|(i, e)| {
            let size = if e.name == ".." {
                "UP--DIR".to_string()
            } else if e.is_dir {
                "SUB-DIR".to_string()
            } else {
                human_size(e.size)
            };
            let date = e.modified.map(format_time).unwrap_or_default();
            let name = truncate(&e.name, name_width);
            let text = if width > info_width + 8 {
                format!("{name:<name_width$} {size:>8} {date:>16}")
            } else {
                truncate(&e.name, width)
            };
            let mut style = base;
            if e.is_dir {
                style = style.fg(DIR_FG).add_modifier(Modifier::BOLD);
            }
            let marked = panel.is_marked(&e.name);
            if marked {
                style = style.fg(MARK_FG).add_modifier(Modifier::BOLD);
            }
            if active && i == panel.cursor {
                style = style
                    .bg(CURSOR_BG)
                    .fg(if marked { MARK_FG } else { CURSOR_FG });
            }
            Line::styled(format!("{text:<width$}"), style)
        })
        .collect();
    frame.render_widget(Paragraph::new(lines).style(base), inner);
}

/// "512 bytes", "5120K", "50M".
fn size_words(bytes: u64) -> String {
    let s = human_size(bytes);
    if s.ends_with(|c: char| c.is_ascii_digit()) {
        format!("{s} bytes")
    } else {
        s
    }
}

/// A rectangle of the given size in the middle of `area`.
fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

/// Clears a box in the middle of the screen and draws its frame. Returns
/// the inside area.
fn dialog_box(frame: &mut Frame, height: u16, title: &str, style: Style) -> Rect {
    let screen = frame.area();
    let width = (screen.width.saturating_sub(4)).clamp(20, 70);
    let area = centered(screen, width, height);
    frame.render_widget(Clear, area);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .style(style)
        .title(Line::from(format!(" {title} ")).centered());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    // Leave a space on each side, like Norton Commander's dialogs.
    Rect {
        x: inner.x + 1,
        width: inner.width.saturating_sub(2),
        ..inner
    }
}

fn rows(area: Rect) -> impl Iterator<Item = Rect> {
    (0..area.height).map(move |i| Rect {
        y: area.y + i,
        height: 1,
        ..area
    })
}

fn draw_dialog(frame: &mut Frame, dialog: &Dialog) {
    let normal = Style::default().bg(DIALOG_BG).fg(DIALOG_FG);
    match dialog {
        Dialog::Input {
            title,
            prompt,
            input,
            ..
        } => {
            let inner = dialog_box(frame, 6, title, normal);
            let mut r = rows(inner);
            let (Some(p), Some(field), _, Some(hint)) = (r.next(), r.next(), r.next(), r.next())
            else {
                return;
            };
            frame.render_widget(Paragraph::new(truncate(prompt, p.width as usize)), p);
            let (shown, cursor) = input.visible(field.width as usize);
            frame.render_widget(
                Paragraph::new(format!("{shown:<w$}", w = field.width as usize))
                    .style(Style::default().bg(CURSOR_BG).fg(CURSOR_FG)),
                field,
            );
            frame.set_cursor_position((field.x + cursor as u16, field.y));
            frame.render_widget(
                Paragraph::new("Enter = OK    Esc = Cancel").centered(),
                hint,
            );
        }
        Dialog::ConfirmDelete { prompt, .. } => {
            let warn = Style::default().bg(WARN_BG).fg(WARN_FG);
            let inner = dialog_box(frame, 5, "Delete", warn);
            let mut r = rows(inner);
            let (Some(p), _, Some(hint)) = (r.next(), r.next(), r.next()) else {
                return;
            };
            frame.render_widget(
                Paragraph::new(truncate(prompt, p.width as usize)).centered(),
                p,
            );
            frame.render_widget(
                Paragraph::new("Enter / Y = Delete    Esc / N = Cancel")
                    .centered()
                    .style(Style::default().add_modifier(Modifier::BOLD)),
                hint,
            );
        }
        Dialog::Errors { title, lines } => {
            let warn = Style::default().bg(WARN_BG).fg(WARN_FG);
            let max_height = frame.area().height.saturating_sub(2).max(5);
            let height = (lines.len() as u16 + 4).min(max_height);
            let inner = dialog_box(frame, height, title, warn);
            let list_height = inner.height.saturating_sub(1);
            let mut text: Vec<Line> = lines.iter().map(|l| Line::from(l.as_str())).collect();
            if text.len() > list_height as usize {
                let hidden = text.len() - list_height as usize + 1;
                text.truncate(list_height as usize - 1);
                text.push(Line::from(format!("... and {hidden} more")));
            }
            let list = Rect {
                height: list_height,
                ..inner
            };
            frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), list);
            let hint = Rect {
                y: inner.y + list_height,
                height: 1,
                ..inner
            };
            frame.render_widget(Paragraph::new("Enter = OK").centered(), hint);
        }
    }
}

fn draw_job(frame: &mut Frame, job: &Job) {
    let normal = Style::default().bg(DIALOG_BG).fg(DIALOG_FG);
    let p = &job.progress;
    let inner = dialog_box(frame, 7, job.kind.ing(), normal);
    let mut r = rows(inner);
    let (Some(name), Some(bar), Some(counts), _, Some(hint)) =
        (r.next(), r.next(), r.next(), r.next(), r.next())
    else {
        return;
    };
    frame.render_widget(
        Paragraph::new(truncate(&p.current, name.width as usize)),
        name,
    );
    let ratio = if p.bytes_total > 0 {
        p.bytes_done as f64 / p.bytes_total as f64
    } else if p.files_total > 0 {
        p.files_done as f64 / p.files_total as f64
    } else {
        0.0
    };
    frame.render_widget(
        Gauge::default()
            .ratio(ratio.clamp(0.0, 1.0))
            .gauge_style(Style::default().fg(Color::Blue).bg(Color::DarkGray)),
        bar,
    );
    frame.render_widget(
        Paragraph::new(format!(
            "Files {} of {}    {} of {}",
            p.files_done,
            p.files_total,
            human_size(p.bytes_done),
            human_size(p.bytes_total)
        ))
        .centered(),
        counts,
    );

    if let Some(dest) = &job.question {
        let warn = Style::default().bg(WARN_BG).fg(WARN_FG);
        let inner = dialog_box(frame, 6, "File exists", warn);
        let mut r = rows(inner);
        let (Some(q1), Some(q2), _, Some(keys)) = (r.next(), r.next(), r.next(), r.next()) else {
            return;
        };
        frame.render_widget(
            Paragraph::new(truncate(&dest.display().to_string(), q1.width as usize)),
            q1,
        );
        frame.render_widget(Paragraph::new("already exists. Overwrite it?"), q2);
        frame.render_widget(
            Paragraph::new("O=Overwrite  S=Skip  A=All  N=None  Esc=Cancel")
                .centered()
                .style(Style::default().add_modifier(Modifier::BOLD)),
            keys,
        );
    } else {
        frame.render_widget(Paragraph::new("Esc = Cancel").centered(), hint);
    }
}

fn draw_keybar(frame: &mut Frame, area: Rect) {
    let cell = (area.width / 10).max(1) as usize;
    let mut spans = Vec::new();
    for (i, label) in FKEYS.iter().enumerate() {
        let num = format!("{}", i + 1);
        spans.push(Span::styled(num.clone(), Style::default().fg(Color::White)));
        let label_width = cell.saturating_sub(num.len());
        spans.push(Span::styled(
            format!("{:<label_width$}", truncate(label, label_width)),
            Style::default().bg(FG).fg(CURSOR_FG),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else if max == 0 {
        String::new()
    } else {
        let mut t: String = s.chars().take(max - 1).collect();
        t.push('~');
        t
    }
}

/// Minimal date formatting without pulling in a date library.
mod chrono_free {
    use std::time::{SystemTime, UNIX_EPOCH};

    /// "YYYY-MM-DD HH:MM" in UTC.
    pub fn format_time(t: SystemTime) -> String {
        let Ok(d) = t.duration_since(UNIX_EPOCH) else {
            return String::new();
        };
        let secs = d.as_secs() as i64;
        let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
        let (y, m, day) = civil_from_days(days);
        format!(
            "{y:04}-{m:02}-{day:02} {:02}:{:02}",
            rem / 3600,
            rem % 3600 / 60
        )
    }

    // Howard Hinnant's days-to-civil algorithm.
    fn civil_from_days(z: i64) -> (i64, u32, u32) {
        let z = z + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
        (y, m, d)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::time::Duration;

        #[test]
        fn formats_dates() {
            let t = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
            assert_eq!(format_time(t), "2023-11-14 22:13");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn screen_shows_both_panels_and_keybar() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("hello.txt"), "hi").unwrap();
        let mut app = App::new(tmp.path().to_path_buf());
        let mut term = Terminal::new(TestBackend::new(100, 20)).unwrap();
        term.draw(|f| draw(f, &mut app)).unwrap();

        let screen: String = term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert_eq!(screen.matches("hello.txt").count(), 2);
        assert!(screen.contains("10Quit"));
        assert!(screen.contains("5Copy"));
    }

    fn screen_text(app: &mut App) -> String {
        let mut term = Terminal::new(TestBackend::new(100, 20)).unwrap();
        term.draw(|f| draw(f, app)).unwrap();
        term.backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect()
    }

    #[test]
    fn dialogs_are_drawn() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("hello.txt"), "hi").unwrap();
        let mut app = App::new(tmp.path().to_path_buf());
        let press = |c| KeyEvent::new(c, KeyModifiers::NONE);

        app.handle_key(press(KeyCode::Insert)); // on "..": just moves down
        app.handle_key(press(KeyCode::Insert)); // marks hello.txt
        assert!(screen_text(&mut app).contains("marked item"));

        app.handle_key(press(KeyCode::F(8)));
        assert!(screen_text(&mut app).contains("Delete 'hello.txt'?"));
        app.handle_key(press(KeyCode::Esc));

        app.handle_key(press(KeyCode::F(7)));
        assert!(screen_text(&mut app).contains("Name of the new folder"));
    }
}
