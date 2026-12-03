mod input;
mod layout;

use std::collections::VecDeque;
use std::env;
use std::io::{self, Stdout};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use crossterm::cursor::Show;
use crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::{Terminal, backend::CrosstermBackend};

use super::terminal::{ExitShortcut, INPUT_LIMIT, Input, Prompt, Tone, text};
use input::Editor;

const TRANSCRIPT_LIMIT: usize = 192 * 1024;
const TRANSCRIPT_ROWS: usize = 1200;
const FRAME_INTERVAL: Duration = Duration::from_millis(24);

#[derive(Default)]
pub(super) struct ScreenInfo {
    pub location: String,
    pub branch: String,
    pub model: String,
    pub context: &'static str,
    pub tools: usize,
}

pub(super) struct Screen {
    terminal: Terminal<CrosstermBackend<Stdout>>,
    mode: ScreenMode,
    view: View,
    last_draw: Instant,
}

struct View {
    info: ScreenInfo,
    editor: Editor,
    prompt: Option<Prompt>,
    transcript: Transcript,
    scroll: usize,
    max_scroll: usize,
    page_size: usize,
    color: bool,
    exit: ExitShortcut,
}

#[derive(Default)]
struct Transcript {
    rows: VecDeque<Row>,
    bytes: usize,
    open: bool,
}

struct Row {
    tone: Tone,
    content: String,
}

#[derive(Default)]
struct ScreenMode {
    active: bool,
}

impl ScreenMode {
    fn enter(&mut self) -> io::Result<()> {
        enable_raw_mode()?;
        if let Err(error) = execute!(io::stdout(), EnterAlternateScreen) {
            let _ = disable_raw_mode();
            return Err(error);
        }
        let _ = execute!(io::stdout(), EnableBracketedPaste);
        self.active = true;
        Ok(())
    }

    fn leave(&mut self) -> io::Result<()> {
        if !self.active {
            return Ok(());
        }
        let _ = execute!(io::stdout(), DisableBracketedPaste);
        let display = execute!(io::stdout(), LeaveAlternateScreen, Show);
        let input = disable_raw_mode();
        self.active = display.is_err() || input.is_err();
        display.and(input)
    }
}

impl Drop for ScreenMode {
    fn drop(&mut self) {
        let _ = self.leave();
    }
}

impl Screen {
    pub fn new() -> Result<Self> {
        let mut mode = ScreenMode::default();
        mode.enter()
            .context("Could not open the terminal screen.")?;
        let terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
        Ok(Self {
            terminal,
            mode,
            view: View {
                info: ScreenInfo::default(),
                editor: Editor::default(),
                prompt: Some(Prompt::Chat),
                transcript: Transcript::default(),
                scroll: 0,
                max_scroll: 0,
                page_size: 1,
                color: env::var_os("NO_COLOR").is_none(),
                exit: ExitShortcut::default(),
            },
            last_draw: Instant::now(),
        })
    }

    pub fn set_info(&mut self, mut info: ScreenInfo) -> Result<()> {
        info.location.retain(|character| !character.is_control());
        info.branch.retain(|character| !character.is_control());
        info.model.retain(|character| !character.is_control());
        self.view.info = info;
        self.draw()
    }

    pub fn set_context(&mut self, context: &'static str, tools: usize) {
        self.view.info.context = context;
        self.view.info.tools = tools;
    }

    pub fn line(&mut self, tone: Tone, value: &str) -> Result<()> {
        self.view.transcript.write(tone, value, true);
        self.draw()
    }

    pub fn chunk(&mut self, value: &str) -> Result<()> {
        self.view.transcript.write(Tone::Plain, value, false);
        if self.last_draw.elapsed() >= FRAME_INTERVAL {
            self.draw()?;
        }
        Ok(())
    }

    pub fn record(&mut self, value: &str) -> Result<()> {
        if value.len() <= INPUT_LIMIT {
            self.view.editor.remember(value);
        }
        self.view.scroll = 0;
        self.line(Tone::User, &format!("You  {value}"))
    }

    pub fn clear(&mut self) -> Result<()> {
        self.view.transcript = Transcript::default();
        self.view.editor.clear_history();
        self.view.scroll = 0;
        self.view.exit.disarm();
        self.draw()
    }

    pub fn read(&mut self, prompt: Prompt, initial: Option<&str>) -> Result<Input> {
        if self.view.exit.is_closing() {
            return Ok(Input::Eof);
        }
        self.view.prompt = Some(prompt);
        self.view.editor.reset(initial.unwrap_or_default());
        loop {
            self.draw()?;
            if let Some(wait) = self.view.exit.remaining()
                && !event::poll(wait)?
            {
                self.view.exit.disarm();
                continue;
            }
            let result = match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    self.handle_key(key, prompt)
                }
                Event::Paste(value) => {
                    self.view.exit.disarm();
                    self.view.editor.paste(&value);
                    None
                }
                _ => None,
            };
            if let Some(result) = result {
                self.view.prompt = None;
                return Ok(result);
            }
        }
    }

    pub fn with_stdio<T>(&mut self, operation: impl FnOnce() -> Result<T>) -> Result<T> {
        self.mode
            .leave()
            .context("Could not pause the terminal screen for Git.")?;
        let output = operation();
        self.mode
            .enter()
            .context("Could not reopen the terminal screen after Git finished.")?;
        self.terminal.clear()?;
        self.draw()?;
        output
    }

    fn handle_key(&mut self, key: KeyEvent, prompt: Prompt) -> Option<Input> {
        let editor = &mut self.view.editor;
        let control = key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT);
        if control && matches!(key.code, KeyCode::Char('c' | 'C')) {
            if key.kind == KeyEventKind::Repeat {
                return None;
            }
            if self.view.exit.press() {
                return Some(Input::Eof);
            }
            editor.reset("");
            return (prompt != Prompt::Chat).then_some(Input::Cancel);
        }

        self.view.exit.disarm();
        if control {
            match key.code {
                KeyCode::Char('d' | 'D') if editor.is_empty() => return Some(Input::Eof),
                KeyCode::Char('d' | 'D') => editor.delete(),
                KeyCode::Char('a' | 'A') => editor.home(),
                KeyCode::Char('e' | 'E') => editor.end(),
                KeyCode::Char('u' | 'U') => editor.reset(""),
                _ => {}
            }
            return None;
        }

        match key.code {
            KeyCode::Enter => return Some(Input::Submit(editor.take())),
            KeyCode::Esc => return Some(Input::Cancel),
            KeyCode::Backspace => editor.backspace(),
            KeyCode::Delete => editor.delete(),
            KeyCode::Left => editor.left(),
            KeyCode::Right => editor.right(),
            KeyCode::Home => editor.home(),
            KeyCode::End => editor.end(),
            KeyCode::Up if prompt == Prompt::Chat => editor.previous(),
            KeyCode::Down if prompt == Prompt::Chat => editor.next(),
            KeyCode::PageUp => {
                self.view.scroll =
                    (self.view.scroll + self.view.page_size).min(self.view.max_scroll);
            }
            KeyCode::PageDown => {
                self.view.scroll = self.view.scroll.saturating_sub(self.view.page_size)
            }
            KeyCode::Char(character) => editor.insert(character),
            _ => {}
        }
        None
    }

    fn draw(&mut self) -> Result<()> {
        let view = &mut self.view;
        self.terminal.draw(|frame| layout::render(frame, view))?;
        self.last_draw = Instant::now();
        Ok(())
    }
}

impl Transcript {
    fn write(&mut self, tone: Tone, value: &str, finish: bool) {
        let value = text(value).replace('\t', "    ");
        if self.rows.back().is_some_and(|row| row.tone != tone) {
            self.open = false;
        }
        if value.is_empty() && finish && !self.open {
            self.rows.push_back(Row {
                tone,
                content: String::new(),
            });
        }
        for part in value.split_inclusive('\n') {
            if !self.open {
                self.rows.push_back(Row {
                    tone,
                    content: String::new(),
                });
            }
            let content = part.trim_end_matches('\n');
            self.rows.back_mut().unwrap().content.push_str(content);
            self.bytes += content.len();
            self.open = !part.ends_with('\n');
        }
        if finish {
            self.open = false;
        }
        while self.rows.len() > TRANSCRIPT_ROWS || self.bytes > TRANSCRIPT_LIMIT {
            if let Some(row) = self.rows.pop_front() {
                self.bytes -= row.content.len();
            }
        }
        self.open &= !self.rows.is_empty();
    }
}
