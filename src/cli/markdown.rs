use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub heading: bool,
    pub code: bool,
    pub link: bool,
}

pub(super) struct Span {
    pub text: String,
    pub style: Style,
}

#[derive(Default)]
pub(super) struct Line {
    pub spans: Vec<Span>,
}

impl Line {
    pub fn bytes(&self) -> usize {
        self.spans.iter().map(|span| span.text.len()).sum()
    }
}

#[derive(Default)]
struct Renderer {
    lines: Vec<Line>,
    line: Line,
    gap: bool,
    lists: Vec<Option<u64>>,
    quote: usize,
    column: usize,
    bold: usize,
    italic: usize,
    strike: usize,
    heading: bool,
    code: bool,
    fenced: bool,
    link: Option<(String, String)>,
}

fn parser(value: &str) -> Parser<'_> {
    Parser::new_ext(
        value,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
    )
}

pub(super) fn render(value: &str, preview: bool) -> Vec<Line> {
    let mut renderer = Renderer::default();
    for (event, range) in parser(value).into_offset_iter() {
        match event {
            Event::Start(tag) => renderer.start(tag),
            Event::End(tag) => renderer.end(tag),
            Event::Text(text) if preview && !renderer.code => {
                // A streamed delimiter may become markup when its closing token arrives.
                renderer.text(&text.replace(['*', '\x60'], ""), false);
            }
            Event::Text(text) if preview && renderer.fenced && range.end == value.len() => {
                renderer.text(without_partial_fence(&text), false);
            }
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                renderer.text(&text, false)
            }
            Event::Code(text) => renderer.text(&text, true),
            Event::SoftBreak | Event::HardBreak => renderer.end_line(false),
            Event::Rule => renderer.block_break(),
            _ => {}
        }
    }
    renderer.end_line(false);
    renderer.lines
}

// The start of the last top-level block separates complete blocks from the
// block that may still change as more streamed text arrives.
pub(super) fn completed_prefix(value: &str) -> usize {
    let mut depth = 0;
    let mut boundary = 0;
    for (event, range) in parser(value).into_offset_iter() {
        match event {
            Event::Start(_) => {
                if depth == 0 {
                    boundary = range.start;
                }
                depth += 1;
            }
            Event::End(_) => depth -= 1,
            Event::Rule if depth == 0 => boundary = range.start,
            _ => {}
        }
    }
    boundary
}

fn without_partial_fence(text: &str) -> &str {
    let start = text.rfind('\n').map_or(0, |index| index + 1);
    let last = text[start..].trim();
    if !last.is_empty()
        && (last.bytes().all(|byte| byte == b'\x60') || last.bytes().all(|byte| byte == b'~'))
    {
        &text[..start]
    } else {
        text
    }
}

impl Renderer {
    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Heading { .. } => {
                self.block_break();
                self.heading = true;
            }
            Tag::CodeBlock(kind) => {
                self.block_break();
                self.code = true;
                self.fenced = matches!(kind, CodeBlockKind::Fenced(_));
            }
            Tag::BlockQuote(_) => {
                self.block_break();
                self.quote += 1;
            }
            Tag::List(start) => {
                self.end_line(false);
                self.lists.push(start);
            }
            Tag::Item => {
                self.end_line(false);
                let indent = "  ".repeat(self.lists.len().saturating_sub(1));
                let bullet = match self.lists.last_mut() {
                    Some(Some(next)) => {
                        let bullet = format!("{next}. ");
                        *next += 1;
                        bullet
                    }
                    _ => "• ".into(),
                };
                self.text(&format!("{indent}{bullet}"), false);
            }
            Tag::Table(_) => self.block_break(),
            Tag::TableHead => {
                self.column = 0;
                self.heading = true;
            }
            Tag::TableRow => self.column = 0,
            Tag::TableCell => {
                if self.column > 0 {
                    self.text("  │  ", false);
                }
                self.column += 1;
            }
            Tag::Strong => self.bold += 1,
            Tag::Emphasis => self.italic += 1,
            Tag::Strikethrough => self.strike += 1,
            Tag::Link { dest_url, .. } => self.link = Some((dest_url.into_string(), String::new())),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Heading(_) => {
                self.heading = false;
                self.block_break();
            }
            TagEnd::CodeBlock => {
                self.code = false;
                self.fenced = false;
                self.block_break();
            }
            TagEnd::BlockQuote(_) => {
                self.quote -= 1;
                self.block_break();
            }
            TagEnd::Paragraph if self.lists.is_empty() => self.block_break(),
            TagEnd::Paragraph | TagEnd::Item | TagEnd::TableRow => self.end_line(false),
            TagEnd::List(_) => {
                self.lists.pop();
                if self.lists.is_empty() {
                    self.block_break();
                }
            }
            TagEnd::TableHead => {
                self.end_line(false);
                self.heading = false;
            }
            TagEnd::Table => self.block_break(),
            TagEnd::Strong => self.bold -= 1,
            TagEnd::Emphasis => self.italic -= 1,
            TagEnd::Strikethrough => self.strike -= 1,
            TagEnd::Link => {
                if let Some((destination, label)) = self.link.take()
                    && !destination.is_empty()
                    && destination != label
                {
                    self.text(&format!(" ({destination})"), false);
                }
            }
            _ => {}
        }
    }

    fn text(&mut self, text: &str, inline_code: bool) {
        let style = Style {
            bold: self.bold > 0,
            italic: self.italic > 0,
            strike: self.strike > 0,
            heading: self.heading,
            code: self.code || inline_code,
            link: self.link.is_some(),
        };
        for piece in text.split_inclusive('\n') {
            if self.line.spans.is_empty() {
                if self.gap && !self.lines.is_empty() {
                    self.lines.push(Line::default());
                }
                self.gap = false;
                if self.quote > 0 && !self.code {
                    self.push(&"  ".repeat(self.quote), Style::default());
                }
            }
            let content = piece.strip_suffix('\n').unwrap_or(piece);
            if let Some((_, label)) = &mut self.link {
                label.push_str(content);
            }
            self.push(content, style);
            if piece.ends_with('\n') {
                self.end_line(self.code);
            }
        }
    }

    fn push(&mut self, text: &str, style: Style) {
        let text = super::terminal::text(text);
        if text.is_empty() {
            return;
        }
        if let Some(last) = self
            .line
            .spans
            .last_mut()
            .filter(|last| last.style == style)
        {
            last.text.push_str(&text);
        } else {
            self.line.spans.push(Span { text, style });
        }
    }

    fn end_line(&mut self, keep_empty: bool) {
        if keep_empty || !self.line.spans.is_empty() {
            self.lines.push(std::mem::take(&mut self.line));
        }
    }

    fn block_break(&mut self) {
        self.end_line(false);
        self.gap = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(lines: &[Line]) -> String {
        lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.text.as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn removes_markup_but_keeps_literal_shell_syntax() {
        let lines = render(
            "### Plan\n\n**Run** \x60git status\x60.\n\n\x60\x60\x60bash\nprintf '**'\nprintf '\x60literal\x60'\n\x60\x60\x60",
            false,
        );
        assert_eq!(
            plain(&lines),
            "Plan\n\nRun git status.\n\nprintf '**'\nprintf '\x60literal\x60'"
        );
        assert!(lines[0].spans[0].style.heading);
        assert!(lines[2].spans[0].style.bold);
        assert!(lines[4].spans[0].style.code);
    }

    #[test]
    fn avoids_printing_partial_markup_during_replies() {
        assert_eq!(
            plain(&render("**Next step and \x60git stat", true)),
            "Next step and git stat"
        );
        assert_eq!(
            plain(&render("\x60\x60\x60bash\ngit status\n\x60\x60", true)),
            "git status"
        );
        assert_eq!(
            completed_prefix("**First** paragraph.\n\nSecond line"),
            "**First** paragraph.\n\n".len()
        );
    }

    #[test]
    fn strips_control_characters_decoded_by_the_markdown_parser() {
        assert_eq!(plain(&render("Hello&#27;[31m", false)), "Hello[31m");
    }
}
