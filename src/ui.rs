//! Drawing the screen: two panels, a status line and the F-key bar.

use chrono_free::format_time;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Paragraph},
};

use crate::app::{App, FKEYS, Side};
use crate::fs::human_size;
use crate::panel::Panel;

const BG: Color = Color::Blue;
const FG: Color = Color::Cyan;
const DIR_FG: Color = Color::White;
const CURSOR_BG: Color = Color::Cyan;
const CURSOR_FG: Color = Color::Black;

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
            if active && i == panel.cursor {
                style = style.bg(CURSOR_BG).fg(CURSOR_FG);
            }
            Line::styled(format!("{text:<width$}"), style)
        })
        .collect();
    frame.render_widget(Paragraph::new(lines).style(base), inner);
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
}
