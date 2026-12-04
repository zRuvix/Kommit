use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph, Wrap};

use super::{Prompt, Row, ScreenInfo, Tone, View};
use crate::cli::markdown;
use crate::cli::terminal::EXIT_HINT;

pub(super) fn render(frame: &mut Frame<'_>, view: &mut View) {
    let size = frame.area();
    let area = size.inner(Margin {
        horizontal: u16::from(size.width >= 28),
        vertical: u16::from(size.height >= 10),
    });
    if area.height < 4 {
        composer(frame, area, view);
        return;
    }

    let header_height = if area.height >= 8 { 2 } else { 1 };
    let composer_height = if area.height >= 7 && area.width >= 18 {
        3
    } else {
        1
    };
    let [header_area, body_area, composer_area, footer_area] = Layout::vertical([
        Constraint::Length(header_height),
        Constraint::Min(0),
        Constraint::Length(composer_height),
        Constraint::Length(1),
    ])
    .areas(area);
    header(frame, header_area, &view.info, view.color);
    transcript(frame, body_area, view);
    composer(frame, composer_area, view);
    footer(frame, footer_area, &view.info, view.color);
}

fn header(frame: &mut Frame<'_>, area: Rect, info: &ScreenInfo, color: bool) {
    let accent = style(Tone::Heading, color);
    let subtle = colored(Color::Rgb(165, 184, 191), color);
    let surface = if color {
        Style::default().bg(Color::Rgb(22, 35, 41))
    } else {
        Style::default()
    };
    let lines = vec![
        Line::from(vec![
            Span::styled("  ●─┐   ", accent),
            Span::styled("Kommit", accent),
            Span::styled(concat!("  v", env!("CARGO_PKG_VERSION")), subtle),
        ]),
        Line::from(vec![
            Span::styled("    └─● ", accent),
            Span::styled(info.location.as_str(), subtle),
        ]),
    ];
    frame.render_widget(Paragraph::new(lines).style(surface), area);
}

fn transcript(frame: &mut Frame<'_>, area: Rect, view: &mut View) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let area = area.inner(Margin {
        horizontal: u16::from(area.width > 20),
        vertical: 0,
    });
    let preview = markdown::render(&view.reply, true);
    let rows = view
        .transcript
        .rows
        .iter()
        .map(|row| match row {
            Row::Text(tone, value) => Line::styled(value.as_str(), style(*tone, view.color)),
            Row::Reply(line) => markdown_line(line, view.color),
        })
        .chain(preview.iter().map(|line| markdown_line(line, view.color)))
        .collect::<Vec<_>>();
    let paragraph = Paragraph::new(rows).wrap(Wrap { trim: false });
    view.max_scroll = paragraph
        .line_count(area.width)
        .saturating_sub(usize::from(area.height));
    view.page_size = usize::from(area.height).saturating_sub(1).max(1);
    view.scroll = view.scroll.min(view.max_scroll);
    let offset = view.max_scroll - view.scroll;
    frame.render_widget(
        paragraph.scroll((u16::try_from(offset).unwrap_or(u16::MAX), 0)),
        area,
    );
}

fn markdown_line(line: &markdown::Line, color: bool) -> Line<'_> {
    Line::from(
        line.spans
            .iter()
            .map(|span| {
                let mut style = Style::default();
                let format = span.style;
                if format.heading || format.bold {
                    style = style.add_modifier(Modifier::BOLD);
                }
                if format.heading && color {
                    style = style.fg(Color::Rgb(113, 224, 222));
                }
                if format.italic {
                    style = style.add_modifier(Modifier::ITALIC);
                }
                if format.strike {
                    style = style.add_modifier(Modifier::CROSSED_OUT);
                }
                if format.link {
                    style = style.add_modifier(Modifier::UNDERLINED);
                }
                if (format.code || format.link) && color {
                    style = style.fg(Color::Rgb(153, 219, 204));
                }
                let text = if span.text.contains('\t') {
                    Cow::Owned(span.text.replace('\t', "    "))
                } else {
                    Cow::Borrowed(span.text.as_str())
                };
                Span::styled(text, style)
            })
            .collect::<Vec<_>>(),
    )
}

fn composer(frame: &mut Frame<'_>, area: Rect, view: &View) {
    if area.height == 0 || area.width < 3 {
        return;
    }
    let (title, placeholder) = match view.prompt {
        Some(Prompt::Chat) => ("Ask Kommit", "Ask about your changes or type /help"),
        Some(Prompt::ConfirmCommit) => (
            "Commit staged changes?",
            "y commit  ·  e edit  ·  Enter cancel",
        ),
        Some(Prompt::ConfirmAction) => ("Allow this Git action?", "y allow  ·  Enter decline"),
        Some(Prompt::EditSubject) => ("Edit commit subject", "Enter a single-line commit subject"),
        None => ("Kommit", "Working…"),
    };

    let accent = style(Tone::Heading, view.color);
    let muted = style(Tone::Muted, view.color);
    let border = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(colored(Color::Rgb(67, 128, 136), view.color))
        .title(Line::styled(format!(" {title} "), accent));
    let input_area = if area.height >= 3 && area.width >= 18 {
        let inner = border.inner(area);
        frame.render_widget(border, area);
        inner
    } else {
        area
    };
    let input_area = input_area.inner(Margin {
        horizontal: u16::from(input_area.width >= 8),
        vertical: 0,
    });
    let text_width = usize::from(input_area.width.saturating_sub(2));
    let (visible, column) = view.editor.viewport(text_width);
    let editing = view.prompt.is_some();
    let entry = if editing && view.exit.remaining().is_some() {
        Span::styled(EXIT_HINT, accent)
    } else if editing && !view.editor.is_empty() {
        Span::raw(visible)
    } else {
        Span::styled(placeholder, muted)
    };
    frame.render_widget(
        Line::from(vec![Span::styled("› ", accent), entry]),
        input_area,
    );
    if editing && text_width > 0 {
        frame.set_cursor_position((input_area.x + 2 + column as u16, input_area.y));
    }
}

fn footer(frame: &mut Frame<'_>, area: Rect, info: &ScreenInfo, color: bool) {
    let branch = if info.branch.is_empty() {
        "no repository"
    } else {
        &info.branch
    };
    let quiet = style(Tone::Muted, color);
    let label = style(Tone::Heading, color);
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(62), Constraint::Percentage(38)]).areas(area);
    let status = Line::from(vec![
        Span::raw(" "),
        Span::styled(branch, label),
        Span::styled("  ·  ", quiet),
        Span::styled(info.model.as_str(), quiet),
    ]);
    let mut keys = vec![
        Span::styled(info.context, label),
        Span::styled("  ·  ", quiet),
        Span::styled(info.approval, label),
        Span::styled(format!("  ·  {} tools", info.tools), quiet),
    ];
    if right.width >= 56 {
        keys.push(Span::styled("  ·  wheel/PgUp scroll", quiet));
    }
    keys.push(Span::raw(" "));
    frame.render_widget(status, left);
    frame.render_widget(Line::from(keys).right_aligned(), right);
}

fn style(tone: Tone, color: bool) -> Style {
    match tone {
        Tone::Plain => Style::default(),
        Tone::Heading => colored(Color::Rgb(113, 224, 222), color).add_modifier(Modifier::BOLD),
        Tone::Muted => colored(Color::Gray, color),
        Tone::Error => colored(Color::LightRed, color).add_modifier(Modifier::BOLD),
        Tone::User => colored(Color::LightGreen, color),
    }
}

fn colored(color: Color, enabled: bool) -> Style {
    if enabled {
        Style::default().fg(color)
    } else {
        Style::default()
    }
}
use std::borrow::Cow;
