use std::env;
use std::io::{self, IsTerminal, Write};
use std::time::{Duration, Instant};

use anyhow::Result;
use rustyline::{Config, DefaultEditor, error::ReadlineError};

use super::screen::{Screen, ScreenInfo};

pub const BANNER: &str = r"
██████╗ ██╗████████╗    ██████╗  ██████╗ ████████╗
██╔════╝ ██║╚══██╔══╝    ██╔══██╗██╔═══██╗╚══██╔══╝
██║  ███╗██║   ██║       ██████╔╝██║   ██║   ██║
██║   ██║██║   ██║       ██╔══██╗██║   ██║   ██║
╚██████╔╝██║   ██║       ██████╔╝╚██████╔╝   ██║
 ╚═════╝ ╚═╝   ╚═╝       ╚═════╝  ╚═════╝    ╚═╝";

pub const HELP: &str = r"  /status                  Show the branch and changed files
  /diff [staged|working]   View a local diff (default: staged)
  /log                     Show recent commits
  /tools                   List Git tools available to chat
  /context [mode]          Set chat context (off, status, staged, working, repo)
  /commit                  Draft and confirm a commit from staged changes
  /pr [base]               Draft a pull request description
  /config                  Show model and context settings
  /about                   Show the GIT BOT banner and version
  /clear                   Clear the screen and conversation
  /exit                    Close GitBot (or press Ctrl+C twice)";

pub(super) const INPUT_LIMIT: usize = 8 * 1024;
pub(super) const EXIT_HINT: &str = "Press Ctrl+C again to exit";
const EXIT_WINDOW: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tone {
    Plain,
    Heading,
    Muted,
    Error,
    User,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Prompt {
    Chat,
    ConfirmCommit,
    EditSubject,
}

impl Prompt {
    fn plain_label(self) -> &'static str {
        match self {
            Self::Chat => "gitbot> ",
            Self::ConfirmCommit => "Commit? [y]es / [e]dit / [Enter] cancel > ",
            Self::EditSubject => "Commit message> ",
        }
    }
}

pub(super) enum Input {
    Submit(String),
    Cancel,
    Eof,
}

#[derive(Default)]
pub(super) enum ExitShortcut {
    #[default]
    Idle,
    Armed(Instant),
    Closing,
}

impl ExitShortcut {
    pub fn press(&mut self) -> bool {
        let now = Instant::now();
        if matches!(self, Self::Armed(deadline) if now < *deadline) {
            *self = Self::Closing;
            true
        } else {
            *self = Self::Armed(now + EXIT_WINDOW);
            false
        }
    }

    pub fn remaining(&self) -> Option<Duration> {
        match self {
            Self::Armed(deadline) => Some(deadline.saturating_duration_since(Instant::now())),
            _ => None,
        }
    }

    pub fn disarm(&mut self) {
        if matches!(self, Self::Armed(_)) {
            *self = Self::Idle;
        }
    }

    pub fn is_closing(&self) -> bool {
        matches!(self, Self::Closing)
    }
}

pub(super) enum Console {
    Plain {
        editor: Option<Box<DefaultEditor>>,
        exit: ExitShortcut,
    },
    Screen(Box<Screen>),
}

impl Console {
    pub fn plain() -> Self {
        Self::Plain {
            editor: None,
            exit: ExitShortcut::default(),
        }
    }

    pub fn chat(plain: bool) -> Self {
        if !plain
            && io::stdin().is_terminal()
            && io::stdout().is_terminal()
            && (cfg!(windows) || env::var("TERM").as_deref() != Ok("dumb"))
        {
            match Screen::new() {
                Ok(screen) => return Self::Screen(Box::new(screen)),
                Err(error) => anstream::eprintln!("GitBot is using line mode. {error:#}"),
            }
        }
        Self::plain()
    }

    pub fn welcome(&mut self, info: ScreenInfo) -> Result<()> {
        match self {
            Self::Screen(screen) => screen.set_info(info),
            Self::Plain { .. } => {
                heading(BANNER);
                println!();
                if info.branch.is_empty() {
                    muted("Open GitBot in a Git repository to use repository commands.");
                } else {
                    muted(&format!("{}  [{}]", info.location, info.branch));
                }
                muted(&format!(
                    "Model  {}     Context  {}     /help for commands",
                    info.model, info.context
                ));
                println!();
                Ok(())
            }
        }
    }

    pub fn context(&mut self, context: &'static str, tools: usize) {
        if let Self::Screen(screen) = self {
            screen.set_context(context, tools);
        }
    }

    pub fn line(&mut self, tone: Tone, value: &str) -> Result<()> {
        match self {
            Self::Screen(screen) => screen.line(tone, value),
            Self::Plain { .. } => {
                match tone {
                    Tone::Heading => heading(&text(value)),
                    Tone::Muted => muted(value),
                    Tone::Error => anstream::eprintln!("\x1b[1;31mGitBot\x1b[0m  {}", text(value)),
                    _ => println!("{}", text(value)),
                }
                Ok(())
            }
        }
    }

    pub fn chunk(&mut self, value: &str) -> Result<()> {
        match self {
            Self::Screen(screen) => screen.chunk(value),
            Self::Plain { .. } => chunk(value),
        }
    }

    pub fn read(&mut self, prompt: Prompt, initial: Option<&str>) -> Result<Input> {
        match self {
            Self::Screen(screen) => screen.read(prompt, initial),
            Self::Plain { editor, exit } => {
                if exit.is_closing() {
                    return Ok(Input::Eof);
                }
                if editor.is_none() {
                    *editor = Some(Box::new(new_editor()?));
                }
                let editor = editor.as_mut().unwrap();
                loop {
                    let value = match initial {
                        Some(value) => {
                            editor.readline_with_initial(prompt.plain_label(), (value, ""))
                        }
                        None => editor.readline(prompt.plain_label()),
                    };
                    match value {
                        Ok(line) => {
                            exit.disarm();
                            return Ok(Input::Submit(line));
                        }
                        Err(ReadlineError::Interrupted) => {
                            if exit.press() {
                                return Ok(Input::Eof);
                            }
                            muted(EXIT_HINT);
                            if prompt != Prompt::Chat {
                                return Ok(Input::Cancel);
                            }
                        }
                        Err(ReadlineError::Eof) => return Ok(Input::Eof),
                        Err(error) => return Err(error.into()),
                    }
                }
            }
        }
    }

    pub fn record(&mut self, input: &str) -> Result<()> {
        match self {
            Self::Screen(screen) => screen.record(input),
            Self::Plain {
                editor: Some(editor),
                ..
            } if input.len() <= INPUT_LIMIT => {
                editor.add_history_entry(input)?;
                Ok(())
            }
            Self::Plain { .. } => Ok(()),
        }
    }

    pub fn clear(&mut self) -> Result<()> {
        match self {
            Self::Screen(screen) => screen.clear(),
            Self::Plain { editor, exit } => {
                exit.disarm();
                if let Some(editor) = editor {
                    editor.clear_history()?;
                    if io::stdout().is_terminal() {
                        editor.clear_screen()?;
                    }
                }
                Ok(())
            }
        }
    }

    pub fn with_stdio<T>(&mut self, operation: impl FnOnce() -> Result<T>) -> Result<T> {
        match self {
            Self::Screen(screen) => screen.with_stdio(operation),
            Self::Plain { .. } => operation(),
        }
    }
}

fn new_editor() -> Result<DefaultEditor> {
    let config = Config::builder().max_history_size(64)?.build();
    Ok(DefaultEditor::with_config(config)?)
}

pub fn text(value: &str) -> String {
    value
        .chars()
        .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\t'))
        .collect()
}

pub fn heading(value: &str) {
    anstream::println!("\x1b[1;96m{value}\x1b[0m");
}

pub fn muted(value: &str) {
    anstream::println!("\x1b[2m{}\x1b[0m", text(value));
}

pub fn error(error: &anyhow::Error) {
    anstream::eprintln!("\x1b[1;31mGitBot\x1b[0m  {}", text(&format!("{error:#}")));
}

pub fn chunk(value: &str) -> Result<()> {
    let mut stdout = io::stdout().lock();
    stdout.write_all(text(value).as_bytes())?;
    stdout.flush()?;
    Ok(())
}
