use kommit_core::RunStatus;
use kommit_core::events::EventKind;
use rune::{El, ScrollSpec, col, el, row, text_input};

use crate::desktop::{BotView, DiffScope, Request};
use crate::state::{Filter, Run, State, runs, trigger_name};
use crate::theme::*;
use crate::ui::{bot_identity, empty};

pub(crate) fn view(s: &State) -> El {
    let header = row()
        .w_full()
        .center_y()
        .gap(12.0)
        .child(heading("Activity").grow(1.0))
        .children(s.current().map(|_| {
            action(
                "activity-bot-settings",
                "Bot settings",
                false,
                State::manage,
            )
        }));
    let body = match s.current() {
        Some(bot) => selected(s, bot),
        None if s.loading => col().child(empty(
            "Loading repositories",
            "Reading the local bot registry.",
            None,
        )),
        None => col().child(empty(
            "Watch your first repository",
            "Choose New bot to track commits and pushes from a Git repository.",
            None,
        )),
    };
    col()
        .key("activity-page")
        .gap(14.0)
        .px(24.0)
        .pt(22.0)
        .pb(18.0)
        .w_full()
        .child(header)
        .child(body.min_h(0.0).grow(1.0))
}

fn selected(s: &State, bot: &BotView) -> El {
    let history = runs(&bot.events);
    let commit_count: usize = history.iter().map(|run| run.commits).sum();
    let push_count = bot
        .events
        .iter()
        .filter(|event| matches!(event.kind, EventKind::Push { ok: true, .. }))
        .count();
    let fail_count = history
        .iter()
        .filter(|run| run.status == Some(RunStatus::Failed))
        .count();
    let branch = bot.events.iter().rev().find_map(|event| match &event.kind {
        EventKind::RunStarted { branch, .. } => branch.as_deref(),
        _ => None,
    });
    let changes = s.changes.is_some();
    let tabs = row()
        .gap(5.0)
        .center_y()
        .child(tab("runs-tab", "Run history", !changes, |s| {
            s.changes = None;
        }))
        .child(tab("changes-tab", "Local changes", changes, |s| {
            if s.changes.is_none() {
                s.request_diff(DiffScope::Working);
            }
        }));
    let content = if let Some(scope) = s.changes {
        changes_view(s, scope)
    } else {
        history_view(s, &history, bot.running)
    };
    col()
        .w_full()
        .gap(9.0)
        .child(repository(
            bot,
            branch,
            [commit_count, push_count, fail_count],
        ))
        .child(tabs)
        .child(content.grow(1.0).min_h(0.0))
}

fn repository(bot: &BotView, branch: Option<&str>, [commits, pushes, failures]: [usize; 3]) -> El {
    panel()
        .key("activity-repository")
        .radius(12.0)
        .px(13.0)
        .py(9.0)
        .gap(7.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(bot_identity(bot, true))
                .children(branch.map(|branch| {
                    line(format!("Last branch  {branch}"), SMALL, MUTED)
                        .truncate()
                        .max_w(170.0)
                        .shrink()
                })),
        )
        .child(
            row()
                .w_full()
                .gap(13.0)
                .center_y()
                .pl(55.0)
                .flex_wrap()
                .child(stat(commits, "commit", "commits"))
                .child(stat(pushes, "push", "pushes"))
                .child(stat(failures, "failed run", "failed runs")),
        )
}

fn stat(count: usize, singular: &str, plural: &str) -> El {
    line(
        format!("{count} {}", if count == 1 { singular } else { plural }),
        SMALL,
        QUIET,
    )
}

fn tab(key: &str, caption: &str, selected: bool, handler: impl Fn(&mut State) + 'static) -> El {
    let node = row()
        .key(key)
        .role("button")
        .label(caption)
        .h(34.0)
        .px(10.0)
        .center()
        .child(line(caption, LABEL, if selected { ACCENT } else { MUTED }));
    interactive(node, selected).on_press(handler)
}

fn history_view(s: &State, history: &[Run<'_>], running: bool) -> El {
    let search = text_input(&s.search, SMALL)
        .key("activity-search")
        .label("Search activity")
        .placeholder("Search activity", color(QUIET))
        .help(if cfg!(target_os = "macos") {
            "Search activity (⌘F)"
        } else {
            "Search activity (Ctrl+F)"
        })
        .color(color(INK))
        .h(34.0)
        .w(185.0)
        .shrink()
        .min_w(95.0)
        .px(11.0)
        .py(7.0)
        .radius(8.0)
        .fill(color(PANEL))
        .no_focus_ring()
        .focus_fill(color(HOVER))
        .on_edit(|s: &mut State| &mut s.search);
    let filters = row()
        .gap(4.0)
        .grow(1.0)
        .center_y()
        .child(tab(
            "filter-all",
            "All runs",
            s.filter == Filter::All,
            |s| s.filter = Filter::All,
        ))
        .child(tab(
            "filter-commits",
            "Commits",
            s.filter == Filter::Commits,
            |s| s.filter = Filter::Commits,
        ))
        .child(tab(
            "filter-issues",
            "Issues",
            s.filter == Filter::Issues,
            |s| s.filter = Filter::Issues,
        ));
    let toolbar = row()
        .key("run-toolbar")
        .gap(7.0)
        .center_y()
        .w_full()
        .child(filters)
        .child(search)
        .child(action("refresh-workspace", "Refresh", false, |s| {
            s.send(Request::Refresh)
        }));
    let query = s.search.text.trim().to_lowercase();
    let mut matches = history
        .iter()
        .filter(|run| run.matches(s.filter, &query))
        .peekable();
    let content = if matches.peek().is_none() {
        let (title, detail) = if history.is_empty() {
            (
                "No runs yet",
                "The first hook-triggered or manual run will show up here.",
            )
        } else {
            ("No matching runs", "Try another search or choose All runs.")
        };
        empty(title, detail, None)
    } else {
        panel()
            .key("run-list")
            .padding(5.0)
            .children(matches.map(|run| run_row(s, run, running)))
    };
    col()
        .key("run-history")
        .w_full()
        .gap(8.0)
        .child(toolbar)
        .child(
            col()
                .key(format!(
                    "history-scroll-{}",
                    s.selected.as_deref().unwrap_or_default()
                ))
                .w_full()
                .min_h(0.0)
                .grow(1.0)
                .scroll(ScrollSpec::default())
                .child(content),
        )
}

fn run_row(s: &State, run: &Run<'_>, running: bool) -> El {
    let (status, ink) = match run.status {
        Some(RunStatus::Committed) => ("Committed", MINT),
        Some(RunStatus::Failed) => ("Failed", CORAL),
        Some(RunStatus::Nothing) => ("No changes", MUTED),
        None if run.skipped => ("Skipped", AMBER),
        None if running => ("Running", BLUE),
        None => ("Incomplete", MUTED),
    };
    let subject = run.events.iter().find_map(|event| match &event.kind {
        EventKind::Commit { subject, .. } => Some(subject.as_str()),
        _ => None,
    });
    let title = subject.unwrap_or_else(|| trigger_name(run.trigger));
    let trigger = if subject.is_none() {
        "".to_owned()
    } else {
        format!("{}  ·  ", trigger_name(run.trigger))
    };
    let stamp = run.events.first().map_or("", |event| event.at.as_str());
    let when = stamp.get(..16).unwrap_or(stamp).replace('T', " ");
    let extra = match run.commits.saturating_sub(1) {
        0 => String::new(),
        1 => "  ·  +1 commit".into(),
        count => format!("  ·  +{count} commits"),
    };
    let expanded = s.expanded.as_deref() == Some(run.id);
    let id = run.id.to_owned();
    let button = row()
        .key(format!("run-{}", run.id))
        .role("button")
        .expanded(expanded)
        .label(title)
        .w_full()
        .min_h(61.0)
        .px(13.0)
        .py(7.0)
        .gap(11.0)
        .center_y()
        .child(dot(6.0, color(ink)))
        .child(
            col()
                .min_w(0.0)
                .grow(1.0)
                .gap(3.0)
                .child(line(title, LABEL, INK).truncate())
                .child(meta(format!("{trigger}{when} UTC{extra}")).truncate()),
        )
        .child(line(status, SMALL, MUTED).shrink_by(0.0))
        .child(line(if expanded { "−" } else { "+" }, LABEL, MUTED));
    let mut item = col().w_full().key(format!("run-item-{}", run.id)).child(
        interactive(button, expanded).on_press(move |s: &mut State| {
            s.expanded = if s.expanded.as_ref() == Some(&id) {
                None
            } else {
                Some(id.clone())
            };
        }),
    );
    if expanded {
        item = item.child(details(s, run).pt(9.0));
    }
    item
}

fn details(s: &State, run: &Run<'_>) -> El {
    let mut body = col().key("run-details").w_full().px(14.0).pb(14.0).gap(8.0);
    let mut summary = vec![trigger_name(run.trigger).to_owned()];
    for event in &run.events {
        let (text, paint) = match &event.kind {
            EventKind::Commit { sha, subject } => {
                let sha = sha.chars().take(7).collect::<String>();
                let message = format!("{sha}  {subject}");
                summary.push(message.clone());
                (message, MINT)
            }
            EventKind::RunStarted {
                request,
                agent_message,
                ..
            } => {
                if let Some(request) = request {
                    body = body.child(line(format!("Request: {request}"), BODY, MUTED).wrap());
                }
                if let Some(message) = agent_message {
                    body = body.child(line(message, BODY, INK).wrap());
                }
                continue;
            }
            EventKind::Push { ok, detail } => {
                let message = format!("{}  {detail}", if *ok { "Pushed" } else { "Push failed" });
                summary.push(message.clone());
                (message, if *ok { BLUE } else { CORAL })
            }
            EventKind::Report { text } => (text.clone(), MUTED),
            EventKind::Skipped { reason, .. } => (reason.clone(), MUTED),
            EventKind::RunFinished {
                error: Some(error), ..
            } => (error.clone(), CORAL),
            EventKind::Tool { name, summary } if s.preferences.show_git_steps => {
                (format!("{name}  {summary}"), QUIET)
            }
            EventKind::ToolFailed { name, error } => (format!("{name}  {error}"), CORAL),
            _ => continue,
        };
        body = body.child(line(text, BODY, paint).wrap_anywhere());
    }
    let summary = summary.join("\n");
    if summary.contains('\n') {
        body = body.child(
            row().child(
                button("copy-run", "Copy summary", false, true)
                    .on_press_tx(move |_: &mut State, tx| copy(tx, summary.clone())),
            ),
        );
    }
    slide_in(body)
}

fn changes_view(s: &State, scope: DiffScope) -> El {
    let controls = row()
        .gap(5.0)
        .center_y()
        .w_full()
        .child(tab(
            "diff-working",
            "Working tree",
            scope == DiffScope::Working,
            |s| s.request_diff(DiffScope::Working),
        ))
        .child(tab(
            "diff-staged",
            "Staged",
            scope == DiffScope::Staged,
            |s| s.request_diff(DiffScope::Staged),
        ))
        .child(el().grow(1.0))
        .child(action("diff-refresh", "Refresh diff", false, move |s| {
            s.request_diff(scope)
        }));
    let frame = match &s.diff {
        None => empty("Reading changes", "Loading the local Git diff.", None),
        Some(Err(error)) => empty("Git diff unavailable", error, None),
        Some(Ok(changes)) if changes.patch.is_empty() => empty(
            "No changes in this view",
            &format!(
                "{} changed paths across the repository. Untracked files are excluded from Git patches.",
                changes.path_count
            ),
            None,
        ),
        Some(Ok(changes)) => {
            let mut patch = panel().padding(12.0).gap(1.0).child(
                meta(format!(
                    "{}  ·  {} changed paths",
                    changes.branch, changes.path_count
                ))
                .pb(8.0),
            );
            for (index, content) in changes.patch.lines().take(280).enumerate() {
                let ink = match content.as_bytes().first() {
                    Some(b'+') if !content.starts_with("+++") => MINT,
                    Some(b'-') if !content.starts_with("---") => CORAL,
                    Some(b'@') => BLUE,
                    _ => MUTED,
                };
                patch = patch.child(
                    row()
                        .key(format!("diff-line-{index}"))
                        .w_full()
                        .px(7.0)
                        .child(line(content, TEXT_MONO, ink).wrap_anywhere()),
                );
            }
            if changes.patch.lines().count() > 280 {
                patch = patch.child(meta("Showing the first 280 lines.").pt(8.0));
            }
            patch
        }
    };
    col()
        .key("local-changes")
        .w_full()
        .gap(8.0)
        .child(controls)
        .child(
            col()
                .key(format!(
                    "changes-scroll-{}",
                    s.selected.as_deref().unwrap_or_default()
                ))
                .w_full()
                .min_h(0.0)
                .grow(1.0)
                .scroll(ScrollSpec::default())
                .child(frame),
        )
}
