use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Clear, Padding, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState,
    Wrap,
};
use unicode_width::UnicodeWidthStr;

use crate::app::{Action, App, Overlay};
use crate::packages::{Cleanup, Source};

const ACCENT: Color = Color::Blue;
const MUTED: Color = Color::White;
const SELECTED: Color = Color::Cyan;
const GOOD: Color = Color::Green;
const WARN: Color = Color::Yellow;
const ERROR: Color = Color::Red;

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    app.hits.clear();
    app.details_area = Rect::default();
    if area.width < 28 || area.height < 8 {
        frame.render_widget(
            Paragraph::new("󰏗 Colis · Enlarge the terminal").wrap(Wrap { trim: true }),
            area,
        );
        return;
    }
    let [heading, search, content, notice, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(u16::from(app.source != Source::Clean)),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);
    let count = if app.source == Source::Clean {
        "3 cleanup tools".to_owned()
    } else if app.source == Source::Updates {
        format!("{} updates ", app.len()).trim_end().to_owned()
    } else if app.filter.is_empty() {
        format!("{} packages  ·  {} marked", app.total(), app.marked())
    } else {
        format!(
            "{}/{} packages  ·  {} marked",
            app.len(),
            app.total(),
            app.marked()
        )
    };
    frame.render_widget(
        Line::from(format!("{count} ")).style(MUTED).right_aligned(),
        heading,
    );
    frame.render_widget(
        Line::from(" 󰏗 Colis ").style(Style::new().fg(ACCENT).bold()),
        heading,
    );

    let mut body = content;
    if app.source != Source::Clean {
        let line = if app.searching {
            Line::from(vec![
                Span::styled("  Filter  ", Style::new().fg(ACCENT).bold()),
                Span::raw(&app.filter),
            ])
        } else if app.filter.is_empty() {
            Line::styled("  / to filter package names", MUTED)
        } else {
            Line::from(vec![
                Span::styled("  Filter  ", MUTED),
                Span::raw(&app.filter),
            ])
        };
        frame.render_widget(line, search);
        app.hits.push((search, Action::Search));
        if app.searching && app.overlay.is_none() {
            let x = (("  Filter  ".width() + app.filter.width()) as u16).min(search.width - 1);
            frame.set_cursor_position((search.x + x, search.y));
        }
    }

    let shell = panel(app.searching);
    body = shell.inner(body);
    frame.render_widget(shell, content);
    let tabs = Source::ALL.map(|source| {
        let label = if area.width < 38 {
            match source {
                Source::Repo => "1 󰏗",
                Source::Aur => "2 󰣇",
                Source::Installed => "3 󰄬",
                Source::Clean => "4 󰃢",
                Source::Updates => "5 󰚰",
            }
        } else if area.width < 66 {
            match source {
                Source::Repo => "󰏗 Repo",
                Source::Aur => "󰣇 AUR",
                Source::Installed => "󰄬 Local",
                Source::Clean => "󰃢 Clean",
                Source::Updates => "󰚰 Updates",
            }
        } else {
            source.title()
        };
        let style = if app.source == source {
            highlight()
        } else {
            Style::new().fg(MUTED)
        };
        (format!(" {label} "), style, Action::Source(source))
    });
    let inner_top = Rect::new(content.x + 1, content.y, content.width - 2, 1);
    tabs_bar(frame, app, inner_top, tabs);

    if app.details_only {
        details(frame, app, body, true);
    } else if area.width >= 78 {
        let [left, right] =
            Layout::horizontal([Constraint::Percentage(43), Constraint::Percentage(57)])
                .areas(body);
        list(frame, app, left);
        details(frame, app, right, app.details_focused);
    } else {
        app.details_focused = false;
        list(frame, app, body);
    }

    let (error, message) = app
        .notice
        .as_ref()
        .map(|(error, text)| (*error, text.as_str()))
        .unwrap_or((
            false,
            if app.source == Source::Clean {
                "Review a cleanup task before running it."
            } else if app.source == Source::Updates {
                "Enter reviews a system upgrade of everything listed."
            } else if app.details_only {
                "Alt+P returns to the catalog."
            } else {
                "Enter reviews the current package or the marked batch."
            },
        ));
    let icon = if error { "󰀪" } else { "ⓘ" };
    frame.render_widget(
        Line::styled(
            format!(" {icon} {}", message.lines().next().unwrap_or_default()),
            if error { ERROR } else { MUTED },
        ),
        notice,
    );
    let mut keys = vec![("Enter", app.source.action(), Action::Review)];
    if area.width >= 70 && app.source != Source::Clean {
        if app.source != Source::Updates {
            keys.push(("Tab", "Mark", Action::ToggleMark));
        }
        keys.push(("/", "Filter", Action::Search));
    }
    if area.width >= 39 {
        keys.push(("Alt+P", "Details", Action::Details));
    }
    if area.width >= 82 {
        keys.push(("F5", "Reload", Action::Reload));
    }
    keys.extend([("?", "Help", Action::Help), ("q", "Quit", Action::Quit)]);
    key_bar(frame, app, footer, &keys);
    if app.overlay.is_some() {
        overlay(frame, app, area);
    }
}

fn panel(focused: bool) -> Block<'static> {
    Block::new()
        .borders(Borders::ALL)
        .border_style(if focused { ACCENT } else { MUTED })
}

fn highlight() -> Style {
    Style::new()
        .fg(Color::Black)
        .bg(SELECTED)
        .add_modifier(Modifier::BOLD)
}

fn list(frame: &mut Frame, app: &mut App, area: Rect) {
    let title = if app.source == Source::Clean {
        " 󰃢 Tasks "
    } else if app.source == Source::Updates {
        " 󰚰 Updates "
    } else {
        " 󰏖 Packages "
    };
    let block = panel(true).title(Line::styled(title, Style::new().fg(ACCENT).bold()));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    app.fit_list(inner.height as usize);
    if app.len() == 0 {
        let (error, status) = app.list_status();
        frame.render_widget(
            Paragraph::new(format!(" {status}"))
                .style(if error { ERROR } else { MUTED })
                .wrap(Wrap { trim: true }),
            inner,
        );
        return;
    }
    for index in app.offset..app.len().min(app.offset + app.list_height) {
        let selected = index == app.cursor;
        let row = Rect::new(
            inner.x,
            inner.y + (index - app.offset) as u16,
            inner.width,
            1,
        );
        let pointer = if selected { "▌" } else { " " };
        let line = if app.source == Source::Clean {
            Line::raw(format!("{pointer} {} ", Cleanup::ALL[index].name()))
        } else if let Some((package, marked)) = app.row(index) {
            let flag = if marked {
                "󰄬"
            } else if package.installed {
                "●"
            } else {
                "·"
            };
            let flag_style = if selected {
                highlight()
            } else if marked || package.installed {
                GOOD.into()
            } else {
                MUTED.into()
            };
            let name = format!(" {} ", package.name);
            let mut spans = vec![
                Span::raw(pointer),
                Span::styled(flag, flag_style),
                Span::raw(name.clone()),
            ];
            let metadata = [&package.repo, &package.version]
                .into_iter()
                .filter(|value| !value.is_empty())
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("  ");
            let available = usize::from(row.width).saturating_sub(3 + name.width());
            if !metadata.is_empty() && available > metadata.width() {
                spans.push(Span::styled(
                    format!("{metadata:>available$}"),
                    if selected { highlight() } else { MUTED.into() },
                ));
            }
            Line::from(spans)
        } else {
            continue;
        };
        let style = if selected {
            highlight()
        } else {
            Style::default()
        };
        frame.render_widget(Paragraph::new(line).style(style), row);
        app.hits.push((row, Action::Row(index)));
    }
    if app.len() > app.list_height && inner.height > 1 {
        scrollbar(frame, area, app.len() - app.list_height + 1, app.offset);
    }
}

fn details(frame: &mut Frame, app: &mut App, area: Rect, focused: bool) {
    app.details_area = area;
    let block = panel(focused)
        .title(Line::styled(
            " ⓘ Details ",
            Style::new().fg(if focused { ACCENT } else { MUTED }).bold(),
        ))
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines = app.details.lines().map(detail_line).collect::<Vec<_>>();
    scrolling(
        frame,
        inner,
        area,
        Paragraph::new(lines),
        &mut app.detail_scroll,
    );
}

fn detail_line(line: &str) -> Line<'_> {
    if let Some((label, value)) = line.split_once(" : ") {
        return Line::from(vec![
            Span::styled(
                format!("{}  ", label.trim_end()),
                Style::new().fg(ACCENT).bold(),
            ),
            Span::raw(value),
        ]);
    }
    Line::raw(line)
}

fn overlay(frame: &mut Frame, app: &mut App, area: Rect) {
    app.hits.clear();
    let width = area.width.saturating_sub(4).min(76);
    let height = area.height.saturating_sub(2).min(24);
    let rect = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    let (title, color, text, can_apply) = match &app.overlay {
        Some(Overlay::Help) => (" 󰋖 Keyboard shortcuts ", ACCENT, HELP, false),
        Some(Overlay::Preparing) => (
            " 󰔟 Preparing review ",
            ACCENT,
            "Checking package information…",
            false,
        ),
        Some(Overlay::Review(review)) => (
            " 󰏗 Review transaction ",
            WARN,
            review.summary.as_str(),
            true,
        ),
        Some(Overlay::Error(error)) => (
            " 󰀪 Could not prepare transaction ",
            ERROR,
            error.as_str(),
            false,
        ),
        None => return,
    };
    frame.render_widget(Clear, rect);
    let block = panel(true)
        .border_style(color)
        .title(Line::styled(title, Style::new().fg(color).bold()))
        .padding(Padding::horizontal(1));
    let [body, footer] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(block.inner(rect));
    frame.render_widget(block, rect);
    app.overlay_height = body.height;
    scrolling(
        frame,
        body,
        rect,
        Paragraph::new(text),
        &mut app.overlay_scroll,
    );
    if can_apply {
        key_bar(
            frame,
            app,
            footer,
            &[
                ("Esc", "Cancel", Action::Back),
                ("Y", "Run", Action::Proceed),
            ],
        );
    } else {
        key_bar(frame, app, footer, &[("Esc", "Close", Action::Back)]);
    }
}

fn scrolling(
    frame: &mut Frame,
    inner: Rect,
    border: Rect,
    paragraph: Paragraph<'_>,
    offset: &mut u16,
) {
    let paragraph = paragraph.wrap(Wrap { trim: false });
    let max = paragraph
        .line_count(inner.width)
        .saturating_sub(inner.height as usize);
    *offset = (*offset).min(max.min(u16::MAX as usize) as u16);
    frame.render_widget(paragraph.scroll((*offset, 0)), inner);
    if max > 0 {
        scrollbar(frame, border, max + 1, *offset as usize);
    }
}

fn scrollbar(frame: &mut Frame, area: Rect, positions: usize, offset: usize) {
    let mut state = ScrollbarState::new(positions).position(offset);
    frame.render_stateful_widget(
        Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(Some("│"))
            .track_style(MUTED)
            .thumb_symbol("┃")
            .thumb_style(ACCENT),
        Rect::new(
            area.x,
            area.y + 1,
            area.width,
            area.height.saturating_sub(2),
        ),
        &mut state,
    );
}

fn key_bar(frame: &mut Frame, app: &mut App, area: Rect, keys: &[(&str, &str, Action)]) {
    let width = keys
        .iter()
        .map(|(key, label, _)| key.width() + label.width() + 3)
        .sum::<usize>() as u16;
    let mut x = area.x + area.width.saturating_sub(width) / 2;
    for &(key, label, action) in keys {
        let width = (key.width() + label.width() + 3) as u16;
        if x + width > area.right() {
            break;
        }
        let rect = Rect::new(x, area.y, width, 1);
        frame.render_widget(
            Line::from(vec![
                Span::styled(format!(" {key}"), Style::new().fg(ACCENT).bold()),
                Span::styled(format!(" {label} "), MUTED),
            ]),
            rect,
        );
        app.hits.push((rect, action));
        x += width;
    }
}

fn tabs_bar(
    frame: &mut Frame,
    app: &mut App,
    area: Rect,
    buttons: [(String, Style, Action); Source::ALL.len()],
) {
    let mut x = area.x;
    for (text, style, action) in buttons {
        let width = text.width() as u16;
        if x + width > area.right() {
            break;
        }
        let rect = Rect::new(x, area.y, width, 1);
        frame.render_widget(Line::styled(text, style), rect);
        app.hits.push((rect, action));
        x += width;
    }
}

const HELP: &str = "\
󰓩 Sources
  1–5 / Alt+R, A, I, C, G  Repositories, AUR, installed, cleanup, updates
  F5                   Reload package data (keeps marks)

󰍉 Browse
  ↑ ↓ / PgUp PgDn      Move through packages or the focused details
  Home / End           Jump to the first or last line
  /                    Filter by name (space separates terms)
  Enter / Esc          Leave the filter editor
  Ctrl+U               Clear the filter while typing
  Tab                  Mark or unmark a package and move down
  Esc                  Clear the filter, then the marks
  Alt+P                Toggle full-width details
  Alt+J/K, Alt+D/U     Scroll details
  Click / wheel        Select a row, use buttons, scroll the pane

󰏗 Transactions
  Enter                Review the highlighted item or marked batch;
                       in Updates, a system upgrade of the whole list
  Y                    Run the reviewed command
  Esc / N              Cancel review

󰋖 General
  ? / F1               Show or hide shortcuts
  q / Ctrl+Q           Quit, or close the open window";
