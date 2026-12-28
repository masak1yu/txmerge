use std::sync::atomic::Ordering;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use unicode_width::UnicodeWidthChar;

use super::{center_popup, draw_close_button};
use crate::app::App;
use crate::update::{RELEASES_URL, sanitize};
use crate::update_session::{Available, UpdateSession, UpdateState};

pub fn draw(f: &mut Frame, app: &App, area: Rect) {
    let Some(session) = &app.update else {
        return;
    };
    let popup = center_popup(area, 76.min(area.width), 20.min(area.height));
    if popup.is_empty() {
        return;
    }
    f.render_widget(Clear, popup);
    let block = Block::default()
        .title(" Update ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan));
    let inner = block.inner(popup);
    f.render_widget(block, popup);
    draw_close_button(f, popup);
    if inner.is_empty() {
        return;
    }

    let (body, hint) = content(session, &app.updater.current);
    let lines = wrap(&sanitize(&body), usize::from(inner.width));
    let footer = u16::from(inner.height > 1);
    let height = inner.height - footer;
    let max = u16::try_from(lines.len())
        .unwrap_or(u16::MAX)
        .saturating_sub(height);
    session.max_scroll.set(max);
    let visible: Vec<Line> = lines
        .into_iter()
        .skip(usize::from(session.scroll.min(max)))
        .take(usize::from(height))
        .map(Line::from)
        .collect();
    let text = Paragraph::new(visible).style(Style::default().fg(Color::White));
    f.render_widget(text, Rect { height, ..inner });
    if footer == 1 {
        let area = Rect {
            y: inner.y + height,
            height: 1,
            ..inner
        };
        let hint = Paragraph::new(hint).style(Style::default().fg(Color::DarkGray));
        f.render_widget(hint, area);
    }
}

/// 本文とキーの案内
fn content(session: &UpdateSession, current: &str) -> (String, &'static str) {
    const CLOSE: &str = "Esc: close";
    match &session.state {
        UpdateState::Checking => ("Checking for updates...".into(), "Esc: cancel"),
        UpdateState::UpToDate => (format!("txmerge {current} is up to date."), CLOSE),
        UpdateState::Available(Available {
            version,
            notes,
            plan,
        }) => {
            let mut text = format!("New version available: {version} (current {current})\n");
            let hint = match plan {
                Ok(_) => "Enter/y: update  Esc/n: close  Up/Down: scroll",
                Err(blocker) => {
                    text += &format!("Cannot update here: {blocker}.\n{RELEASES_URL}\n");
                    "Esc/n: close  Up/Down: scroll"
                }
            };
            text += "\n";
            text += notes;
            (text, hint)
        }
        UpdateState::Downloading { version, total } => {
            let received = session.received.load(Ordering::Relaxed);
            let text = if *total > 0 && received >= *total {
                format!("Installing {version}...")
            } else {
                let percent = received.saturating_mul(100) / (*total).max(1);
                let mib = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
                format!(
                    "Downloading {version}... {percent}% ({:.1} / {:.1} MiB)",
                    mib(received),
                    mib(*total)
                )
            };
            (text, "Esc: cancel")
        }
        UpdateState::Done { version } => (
            format!(
                "Updated to {version}.\nThe new version will be used the next time you start txmerge."
            ),
            CLOSE,
        ),
        UpdateState::Failed(message) => (format!("{message}\n\n{RELEASES_URL}"), CLOSE),
    }
}

/// Paragraph の折り返しは行数が分からず、スクロールの上限を決められないので自前で折る。
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for source in text.split('\n') {
        let mut line = String::new();
        let mut used = 0;
        for c in source.chars() {
            let w = c.width().unwrap_or(0);
            if used + w > width && !line.is_empty() {
                if c == ' ' {
                    lines.push(std::mem::take(&mut line));
                    used = 0;
                    continue;
                }
                // 空白があれば単語の途中で切らない
                let rest = match line.rfind(' ') {
                    Some(at) if at > 0 => line.split_off(at + 1),
                    _ => String::new(),
                };
                lines.push(std::mem::replace(&mut line, rest));
                used = line.chars().filter_map(UnicodeWidthChar::width).sum();
            }
            line.push(c);
            used += w;
        }
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_lines_are_wrapped() {
        // What: 幅を超える行は単語の区切りで折り、区切れなければ文字で折る。
        assert_eq!(wrap("ab cd ef", 5), ["ab cd", "ef"]);
        assert_eq!(wrap("abcdef\n\nあい", 3), ["abc", "def", "", "あ", "い"]);
    }
}
