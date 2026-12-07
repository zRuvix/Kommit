use std::sync::LazyLock;

use rune::{Cx, El, Pixels, ScrollSpec, col, el, row, text_input};

use crate::activity;
use crate::avatar::{Face, avatar, modern_look};
use crate::desktop::BotView;
use crate::settings;
use crate::state::{Page, SettingsPane, State};
use crate::theme::*;

const BRAND: rune::TextStyle = rune::TextStyle::new(21.0, 680.0).tracking(-0.75).lh(27.0);

static LOGO: LazyLock<Pixels> = LazyLock::new(|| {
    let image = rune::image::png_rgba8(crate::APP_ICON).expect("valid embedded Kommit icon");
    let (width, height) = image.dimensions();
    Pixels::from_rgba(width, height, image.into_raw())
});

pub(crate) fn view(s: &State, cx: &mut Cx<State>) -> El {
    cx.reduced_motion(s.preferences.reduced_motion || cx.system_reduced_motion());
    let content = match s.page {
        Page::Activity => activity::view(s),
        Page::Settings => settings::view(s),
    };
    let mut column = col().grow(1.0).min_w(0.0).h_full().fill(color(BG));
    if let Some((notice, error)) = &s.notice {
        column = column.child(notification(notice, *error));
    }
    row()
        .w_full()
        .h_full()
        .fill(color(BG))
        .child(sidebar(s))
        .child(column.child(content.grow(1.0).min_h(0.0)))
}

fn sidebar(s: &State) -> El {
    let logo = el().key("kommit-logo").size(38.0, 38.0).pixels(&LOGO);
    let nav = col()
        .gap(5.0)
        .w_full()
        .child(nav_item(
            "nav-activity",
            "Activity",
            Page::Activity,
            s.page,
            false,
        ))
        .child(nav_item(
            "nav-settings",
            "Settings",
            Page::Settings,
            s.page,
            true,
        ));
    let mut bots = col().gap(3.0).w_full().pt(3.0).pb(8.0);
    if s.bots.is_empty() {
        bots = bots.child(
            meta(if s.loading {
                "Loading repositories…"
            } else {
                "No repositories yet"
            })
            .px(8.0),
        );
    }
    let show_search = s.bots.len() > 5 || !s.repository_search.text.is_empty();
    let query = s.repository_search.text.trim().to_lowercase();
    let mut matching = s
        .bots
        .iter()
        .filter(|bot| {
            query.is_empty()
                || bot.bot.name.to_lowercase().contains(&query)
                || bot
                    .bot
                    .repo
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(&query)
        })
        .peekable();
    if !s.bots.is_empty() && matching.peek().is_none() {
        bots = bots.child(meta("No matching repositories").px(8.0).py(6.0));
    }
    for bot in matching {
        bots = bots.child(bot_item(s, bot));
    }
    let provider_ready = s.setup.problem.is_none()
        && !s.setup.model.is_empty()
        && !s.setup.key_status.starts_with("missing");
    let provider = row()
        .key("provider-shortcut")
        .role("button")
        .label("Provider settings")
        .w_full()
        .min_h(53.0)
        .px(9.0)
        .gap(9.0)
        .center_y()
        .child(dot(7.0, color(if provider_ready { MINT } else { AMBER })))
        .child(
            col()
                .min_w(0.0)
                .grow(1.0)
                .gap(2.0)
                .child(line(
                    if provider_ready {
                        "Provider configured"
                    } else {
                        "Provider setup"
                    },
                    LABEL,
                    INK,
                ))
                .child(
                    meta(if provider_ready {
                        s.setup.model.clone()
                    } else {
                        "Connect a model".into()
                    })
                    .truncate(),
                ),
        );
    col()
        .key("workspace-sidebar")
        .w(205.0)
        .shrink_by(0.0)
        .h_full()
        .fill(color(RAIL))
        .px(16.0)
        .pt(18.0)
        .pb(12.0)
        .child(
            row()
                .h(40.0)
                .px(7.0)
                .gap(8.0)
                .center_y()
                .child(logo)
                .child(line("Kommit", BRAND, INK)),
        )
        .child(
            button("new-bot", "New bot", true, true)
                .w_full()
                .mt(15.0)
                .help(if cfg!(target_os = "macos") {
                    "New bot (⌘N)"
                } else {
                    "New bot (Ctrl+N)"
                })
                .on_press_tx(|s: &mut State, tx| s.choose_folder(tx)),
        )
        .child(nav.mt(13.0))
        .child(
            line("REPOSITORIES", SMALL.tracking(1.10), QUIET)
                .px(8.0)
                .mt(20.0),
        )
        .children(show_search.then(|| {
            text_input(&s.repository_search, SMALL)
                .key("repository-search")
                .label("Find a repository")
                .placeholder("Find a repository", color(QUIET))
                .color(color(INK))
                .h(32.0)
                .px(9.0)
                .py(6.0)
                .mt(6.0)
                .mb(4.0)
                .radius(8.0)
                .fill(color(PANEL))
                .no_focus_ring()
                .focus_fill(color(HOVER))
                .on_edit(|s: &mut State| &mut s.repository_search)
        }))
        .child(bots.scroll(ScrollSpec::default()).min_h(0.0).grow(1.0))
        .child(
            interactive(provider, false)
                .on_press(|s: &mut State| s.open_settings(SettingsPane::Provider)),
        )
}

fn nav_item(key: &str, label: &str, page: Page, current: Page, settings: bool) -> El {
    let selected = current == page;
    let ink = if selected { ACCENT } else { MUTED };
    let icon = if settings {
        el().size(19.0, 19.0)
            .child(dot(14.0, color(ink)).absolute(2.0, 2.0))
            .child(dot(5.0, color(if selected { RAISED } else { RAIL })).absolute(6.5, 6.5))
    } else {
        row()
            .size(19.0, 19.0)
            .gap(2.5)
            .center_y()
            .child(el().size(3.0, 7.0).radius(1.5).fill(color(ink)))
            .child(el().size(3.0, 15.0).radius(1.5).fill(color(ink)))
            .child(el().size(3.0, 10.0).radius(1.5).fill(color(ink)))
    };
    let body = row()
        .key(key)
        .role("button")
        .label(label)
        .w_full()
        .h(38.0)
        .px(11.0)
        .gap(9.0)
        .center_y()
        .child(icon)
        .child(line(label, LABEL, if selected { INK } else { MUTED }));
    let body = if settings {
        body.help(if cfg!(target_os = "macos") {
            "Settings (⌘,)"
        } else {
            "Settings (Ctrl+,)"
        })
    } else {
        body
    };
    interactive(body, selected).on_press(move |s: &mut State| s.page = page)
}

fn bot_item(s: &State, bot: &BotView) -> El {
    let selected = s.selected.as_ref() == Some(&bot.bot.id);
    let id = bot.bot.id.clone();
    let look = modern_look(bot.bot.avatar());
    let (status, ink, face) = bot_status(bot);
    let item = row()
        .key(format!("repo-{id}"))
        .role("button")
        .label(&bot.bot.name)
        .w_full()
        .h(51.0)
        .px(8.0)
        .gap(9.0)
        .center_y()
        .child(avatar(&look, 36.0, face, false))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(line(&bot.bot.name, LABEL, INK).truncate())
                .child(line(
                    status,
                    SMALL,
                    if face == Face::Ready { QUIET } else { ink },
                )),
        );
    interactive(item, selected).on_press(move |s: &mut State| s.select_repository(id.clone()))
}

pub(crate) fn bot_identity(bot: &BotView, animate: bool) -> El {
    let (status, ink, face) = bot_status(bot);
    let look = modern_look(bot.bot.avatar());
    let identity = row()
        .key(format!("bot-identity-{}", bot.bot.id))
        .grow(1.0)
        .min_w(0.0)
        .gap(10.0)
        .center_y()
        .child(avatar(&look, 45.0, face, animate))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(
                    row()
                        .gap(9.0)
                        .center_y()
                        .child(
                            line(&bot.bot.name, SECTION, INK)
                                .truncate()
                                .min_w(0.0)
                                .shrink(),
                        )
                        .child(
                            row()
                                .gap(5.0)
                                .center_y()
                                .shrink_by(0.0)
                                .child(dot(5.0, color(ink)))
                                .child(line(status, SMALL, MUTED)),
                        ),
                )
                .child(
                    line(bot.bot.repo.display().to_string(), TEXT_MONO, QUIET).truncate_middle(),
                ),
        );
    if animate {
        slide_in(identity)
    } else {
        identity
    }
}

pub(crate) fn bot_status(bot: &BotView) -> (&'static str, &'static str, Face) {
    if bot.running {
        return ("Committing", BLUE, Face::Working);
    }
    if bot.bot.paused {
        return ("Paused", MUTED, Face::Paused);
    }
    if bot.events.iter().rev().find_map(|event| match event.kind {
        kommit_core::events::EventKind::RunFinished { status, .. } => Some(status),
        _ => None,
    }) == Some(kommit_core::RunStatus::Failed)
    {
        return ("Last run failed", CORAL, Face::Failed);
    }
    ("Ready", MINT, Face::Ready)
}

fn notification(notice: &str, error: bool) -> El {
    let ink = if error { CORAL } else { ACCENT };
    row()
        .key("notification")
        .w_full()
        .center_y()
        .px(13.0)
        .py(7.0)
        .gap(10.0)
        .fill(color(RAISED))
        .child(dot(6.0, color(ink)))
        .child(line(notice, SMALL, INK).wrap().grow(1.0).min_w(0.0))
        .child(action("dismiss-notice", "Dismiss", false, |s| {
            s.notice = None
        }))
}

pub(crate) fn empty(title: &str, detail: &str, action: Option<El>) -> El {
    let mut body = panel()
        .center()
        .gap(10.0)
        .min_h(150.0)
        .padding(22.0)
        .child(line(title, SECTION, INK).role("heading"))
        .child(line(detail, BODY, MUTED).wrap().align(rune::Align::Center));
    if let Some(action) = action {
        body = body.child(action.mt(4.0));
    }
    body
}

pub(crate) fn row_info(title: &str, value: impl Into<String>) -> El {
    row()
        .w_full()
        .min_h(43.0)
        .px(12.0)
        .py(8.0)
        .gap(12.0)
        .center_y()
        .child(line(title, LABEL, MUTED).w(112.0).shrink_by(0.0))
        .child(
            line(value, BODY, INK)
                .truncate_middle()
                .min_w(0.0)
                .grow(1.0),
        )
}
