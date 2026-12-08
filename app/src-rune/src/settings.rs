use std::path::PathBuf;

use kommit_core::Avatar;
use rune::{Current, El, ScrollSpec, TextEdit, col, el, row, text_input};

use crate::avatar::{COLORS, Face, SHAPES, avatar, modern_look, preview as blob_preview};
use crate::desktop::{BotView, Edit, Request};
use crate::state::{SettingsPane, State};
use crate::theme::*;
use crate::ui::{bot_identity, bot_status, empty, row_info};

pub(crate) fn view(s: &State) -> El {
    let navigation = row()
        .key("settings-tabs")
        .gap(5.0)
        .center_y()
        .flex_wrap()
        .children(
            [
                (SettingsPane::Bots, "bots-settings", "Bot"),
                (SettingsPane::Agents, "agents-settings", "Coding agents"),
                (
                    SettingsPane::Appearance,
                    "appearance-settings",
                    "Appearance",
                ),
                (SettingsPane::Provider, "provider-settings", "Provider"),
                (SettingsPane::Desktop, "desktop-settings", "Desktop"),
            ]
            .into_iter()
            .map(|(pane, key, title)| pane_button(s, pane, key, title)),
        );
    let mut page = col()
        .key("settings-page")
        .gap(14.0)
        .px(24.0)
        .pt(22.0)
        .pb(18.0)
        .w_full()
        .child(heading("Settings"))
        .child(navigation);
    let (key, content) = match (s.settings, s.current()) {
        (SettingsPane::Provider, _) => ("provider-scroll".into(), provider(s)),
        (SettingsPane::Desktop, _) => ("desktop-scroll".into(), desktop(s)),
        (_, None) => (
            "settings-empty".into(),
            empty("No bots yet", "Choose New bot to add a repository.", None),
        ),
        (pane, Some(bot)) => {
            page = page.child(repository_header(bot, pane == SettingsPane::Bots));
            let (section, content) = match pane {
                SettingsPane::Bots => ("bot", bots(s, bot)),
                SettingsPane::Agents => ("agents", agent_triggers(s, bot)),
                SettingsPane::Appearance => (
                    "appearance",
                    appearance(&modern_look(bot.bot.avatar()), bot_status(bot).2),
                ),
                SettingsPane::Provider | SettingsPane::Desktop => unreachable!("global settings"),
            };
            (format!("{section}-scroll-{}", bot.bot.id), content)
        }
    };
    page.child(
        col()
            .key(key)
            .w_full()
            .min_h(0.0)
            .grow(1.0)
            .scroll(ScrollSpec::default())
            .child(col().w_full().gap(10.0).pb(10.0).child(content)),
    )
}

fn pane_button(s: &State, pane: SettingsPane, key: &str, title: &str) -> El {
    let selected = s.settings == pane;
    let node = row()
        .key(key)
        .label(title)
        .role("button")
        .h(35.0)
        .px(13.0)
        .center()
        .child(line(title, LABEL, if selected { ACCENT } else { MUTED }));
    let node = if selected {
        node.current(Current::Page)
    } else {
        node
    };
    interactive(node, selected).on_press(move |s: &mut State| s.open_settings(pane))
}

fn repository_header(view: &BotView, shows_actions: bool) -> El {
    let mut header = row()
        .key("settings-repository")
        .w_full()
        .min_h(64.0)
        .px(13.0)
        .py(8.0)
        .gap(8.0)
        .center_y()
        .radius(11.0)
        .fill(color(PANEL))
        .child(bot_identity(view, false));
    if shows_actions {
        let repo = view.bot.repo.clone();
        header = header
            .child(action("open-repo", "Open folder", false, move |s| {
                s.send(Request::Open(repo.clone()))
            }))
            .child(
                button(
                    "run-bot",
                    if view.running {
                        "Running…"
                    } else {
                        "Run bot now"
                    },
                    true,
                    !view.running && !view.bot.paused,
                )
                .on_press(|s: &mut State| {
                    if let Some(id) = s.selected.clone() {
                        s.send(Request::Run(id));
                    }
                }),
            );
    }
    header
}

fn bots(s: &State, bot: &BotView) -> El {
    row()
        .key("settings-bots")
        .w_full()
        .gap(12.0)
        .flex_wrap()
        .items_start()
        .child(automation(s, bot).grow(1.0).w(0.0).min_w(245.0))
        .child(management(s, bot).grow(1.0).w(0.0).min_w(245.0))
}

fn block(title: &str) -> El {
    panel()
        .padding(12.0)
        .gap(6.0)
        .child(line(title, SECTION, INK).role("heading").px(8.0).pb(5.0))
}

fn automation(s: &State, view: &BotView) -> El {
    let b = &view.bot;
    let mut settings = block("Automation")
        .gap(3.0)
        .child(
            toggle(
                "bot-pause",
                "Pause bot",
                "Pause automatic runs for this repository.",
                b.paused,
                true,
                |s| s.edit(Edit::Pause),
            )
            .min_h(58.0),
        )
        .child(
            toggle(
                "bot-push",
                "Push after commits",
                "Push commits to the current branch’s remote.",
                b.push,
                true,
                |s| s.edit(Edit::Push),
            )
            .min_h(58.0),
        )
        .child(
            toggle(
                "bot-changelog",
                "Write changelog entries",
                "Add a CHANGELOG.md line to each user-facing commit.",
                b.changelog,
                true,
                |s| s.edit(Edit::Changelog),
            )
            .min_h(58.0),
        )
        .child(
            toggle(
                "bot-quiet",
                "When files go quiet",
                "Watch for settled edits while Kommit is running.",
                b.triggers.quiet,
                true,
                |s| s.edit(Edit::Quiet),
            )
            .min_h(58.0),
        );
    if b.triggers.quiet {
        settings = settings.child(
            row()
                .w_full()
                .gap(7.0)
                .center_y()
                .px(12.0)
                .pb(6.0)
                .child(meta("Seconds").grow(1.0))
                .child(
                    field("quiet-seconds", "Quiet seconds", &s.seconds, |s| {
                        &mut s.seconds
                    })
                    .w(64.0)
                    .on_submit(|s: &mut State, _| s.save_seconds()),
                )
                .child(action("save-quiet", "Save", false, |s| s.save_seconds())),
        );
    }
    settings
}

fn agent_triggers(s: &State, view: &BotView) -> El {
    let triggers = view.bot.triggers;
    let claude = if triggers.claude && !view.claude_hook {
        "Hook missing. Use Repair hooks."
    } else {
        "Run after a Claude Code turn finishes."
    };
    let codex = if triggers.codex && !s.setup.codex_hook {
        "Shared hook missing. Check Provider settings."
    } else {
        "Run after a Codex turn finishes."
    };
    let t3 = if s.setup.t3_cli {
        "Watch completed turns on the local host."
    } else {
        "Install the host CLI to watch turns."
    };
    let grok = if triggers.grok && !s.setup.grok_hook {
        "Hook missing. Use Repair hooks."
    } else {
        "Run after a Grok Build terminal turn finishes."
    };
    let antigravity = if triggers.antigravity && !s.setup.antigravity_hook {
        "Hook missing. Use Repair hooks."
    } else {
        "Run when Antigravity finishes its work."
    };
    let [claude, codex, t3, grok, antigravity] = [
        (
            "bot-claude",
            "Claude Code",
            claude,
            triggers.claude,
            Edit::Claude,
        ),
        ("bot-codex", "Codex", codex, triggers.codex, Edit::Codex),
        ("bot-t3", "T3 Code", t3, triggers.t3, Edit::T3Code),
        (
            "bot-grok",
            "Grok Build",
            grok,
            triggers.grok,
            Edit::GrokBuild,
        ),
        (
            "bot-antigravity",
            "Antigravity",
            antigravity,
            triggers.antigravity,
            Edit::Antigravity,
        ),
    ]
    .map(|(key, title, detail, on, edit)| {
        toggle(key, title, detail, on, true, move |s| s.edit(edit.clone()))
            .w(0.0)
            .min_w(0.0)
            .grow(1.0)
    });
    let pair = |left, right| row().w_full().gap(8.0).child(left).child(right);
    panel()
        .padding(12.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .px(8.0)
                .pb(3.0)
                .gap(8.0)
                .center_y()
                .child(
                    line("Coding agents", SECTION, INK)
                        .role("heading")
                        .grow(1.0),
                )
                .child(
                    button("repair-hooks", "Repair hooks", false, s.setup.cli.is_some()).on_press(
                        |s: &mut State| {
                            if let Some(id) = s.selected.clone() {
                                s.send(Request::ReinstallHooks(id));
                            }
                        },
                    ),
                ),
        )
        .child(pair(claude, codex))
        .child(pair(t3, grok))
        .child(pair(antigravity, el().w(0.0).grow(1.0)))
}

fn appearance(look: &Avatar, face: Face) -> El {
    let preview = el()
        .key("look-preview")
        .size(148.0, 148.0)
        .shrink_by(0.0)
        .center()
        .radius(11.0)
        .fill(color(BG))
        .child(blob_preview(look, face));
    let mut shapes = row().key("shape-choices").w_full().gap(4.0).flex_wrap();
    for (name, shape) in SHAPES {
        let picked = look.shape == shape;
        let option = Avatar {
            shape: shape.into(),
            color: look.color.clone(),
        };
        let choice = el()
            .key(format!("shape-{shape}"))
            .role("button")
            .label(format!("{name} shape"))
            .checked(picked)
            .size(34.0, 34.0)
            .shrink_by(0.0)
            .center()
            .child(avatar(&option, 24.0, Face::Ready, false));
        shapes = shapes.child(
            interactive(choice, picked).on_press(move |s: &mut State| s.edit(Edit::Shape(shape))),
        );
    }
    let mut colors = row().key("color-choices").w_full().gap(4.0).flex_wrap();
    let mut selected_color = None;
    for (name, swatch) in COLORS {
        let picked = look.color.eq_ignore_ascii_case(swatch);
        if picked {
            selected_color = Some(name);
        }
        let choice = el()
            .key(format!("color-{name}"))
            .role("button")
            .label(format!("{name} color"))
            .checked(picked)
            .size(33.0, 33.0)
            .shrink_by(0.0)
            .center()
            .child(
                dot(20.0, color(swatch))
                    .center()
                    .children(picked.then(|| dot(6.0, color(BG)))),
            );
        colors = colors.child(
            interactive(choice, picked).on_press(move |s: &mut State| s.edit(Edit::Color(swatch))),
        );
    }
    let selected_shape = SHAPES
        .iter()
        .find(|(_, shape)| look.shape == *shape)
        .map_or("Custom", |(name, _)| *name);
    let choices = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(5.0)
        .child(line(format!("Shape  ·  {selected_shape}"), LABEL, MUTED))
        .child(shapes)
        .child(
            line(
                format!("Color  ·  {}", selected_color.unwrap_or("Custom")),
                LABEL,
                MUTED,
            )
            .mt(4.0),
        )
        .child(colors);
    block("Bot appearance").child(
        row()
            .w_full()
            .px(8.0)
            .pb(5.0)
            .gap(16.0)
            .center_y()
            .child(preview)
            .child(choices),
    )
}

fn management(s: &State, view: &BotView) -> El {
    let rename = row()
        .gap(7.0)
        .w_full()
        .center_y()
        .px(8.0)
        .child(
            field("bot-name", "Bot name", &s.name, |s| &mut s.name)
                .grow(1.0)
                .min_w(0.0)
                .on_submit(|s: &mut State, _| s.save_name()),
        )
        .child(action("save-name", "Rename", false, |s| s.save_name()));
    let mut body = block("Repository")
        .child(line("Bot name", LABEL, MUTED).px(8.0))
        .child(rename);
    if s.confirm_remove {
        body = body.child(
            col()
                .key("remove-confirm")
                .w_full()
                .gap(9.0)
                .padding(12.0)
                .radius(9.0)
                .fill(color(RAISED))
                .child(
                    line(
                        "Remove this bot and its hooks? The Git history and activity log are kept.",
                        BODY,
                        CORAL,
                    )
                    .wrap(),
                )
                .child(
                    row()
                        .gap(8.0)
                        .child(action("confirm-remove", "Remove bot", true, |s| {
                            if let Some(id) = s.selected.clone() {
                                s.send(Request::Remove(id));
                            }
                            s.confirm_remove = false;
                        }))
                        .child(action("cancel-remove", "Keep bot", false, |s| {
                            s.confirm_remove = false
                        })),
                ),
        );
    } else {
        body = body.child(
            row().px(8.0).pt(7.0).pb(4.0).child(
                button("remove-bot", "Remove bot", false, !view.running)
                    .on_press(|s: &mut State| s.confirm_remove = true),
            ),
        );
    }
    body
}

fn provider(s: &State) -> El {
    let p = &s.setup;
    let has_model = !p.model.is_empty();
    let connected = has_model && !p.key_status.starts_with("missing");
    let label = if connected {
        "Configured"
    } else {
        "Setup needed"
    };
    let mut setup = block("Model configuration")
        .child(
            row()
                .w_full()
                .px(10.0)
                .gap(8.0)
                .center_y()
                .child(pill(label, if connected { MINT } else { AMBER }, RAISED))
                .child(meta("OpenAI-compatible API")),
        )
        .child(row_info(
            "Model",
            if has_model {
                p.model.as_str()
            } else {
                "Choose a model in config.toml"
            },
        ))
        .child(row_info(
            "Endpoint",
            if p.endpoint.is_empty() {
                "—"
            } else {
                p.endpoint.as_str()
            },
        ))
        .child(row_info(
            "API key",
            if p.key_status.is_empty() {
                "—"
            } else {
                p.key_status.as_str()
            },
        ));
    if let Some(problem) = &p.problem {
        setup = setup.child(line(problem, BODY, AMBER).px(10.0).wrap());
    }
    setup = setup
        .child(path_row("Config file", p.config_path.clone()))
        .child(
            row()
                .px(10.0)
                .gap(8.0)
                .flex_wrap()
                .child(action("open-provider", "Edit config file", true, |s| {
                    s.send(Request::OpenConfig)
                }))
                .child(action("refresh-provider", "Refresh status", false, |s| {
                    s.send(Request::Refresh)
                })),
        );
    let cli = p.cli.as_ref().map_or_else(
        || "Install with cargo install --path crates/kommit-cli".into(),
        |path| path.display().to_string(),
    );
    let hooks = block("Agent integrations")
        .child(row_info("Kommit CLI", cli))
        .child(row_info(
            "Codex",
            if p.codex_hook {
                "Installed. Approve changes in Codex using /hooks."
            } else {
                "No shared hook installed."
            },
        ))
        .child(row_info(
            "Claude Code",
            "Installed per repository. Manage hooks in Coding agents.",
        ))
        .child(row_info(
            "T3 Code",
            if p.t3_cli {
                "Local CLI detected."
            } else {
                "Local T3 Code CLI missing."
            },
        ))
        .child(row_info(
            "Grok Build",
            if p.grok_hook {
                "Shared terminal hook installed."
            } else {
                "No shared terminal hook installed."
            },
        ))
        .child(row_info(
            "Antigravity",
            if p.antigravity_hook {
                "Shared Stop hook installed."
            } else {
                "No shared Stop hook installed."
            },
        ))
        .child(
            row()
                .px(10.0)
                .child(action("provider-bots", "Open coding agents", false, |s| {
                    s.open_settings(SettingsPane::Agents)
                })),
        );
    slide_in(
        col()
            .key("settings-provider")
            .w_full()
            .gap(13.0)
            .pb(12.0)
            .child(setup)
            .child(hooks),
    )
}

fn desktop(s: &State) -> El {
    let controls = block("Appearance and behavior")
        .child(toggle(
            "pref-motion",
            "Reduce motion",
            "Use calmer transitions and rest animated avatars.",
            s.preferences.reduced_motion,
            true,
            |s| s.update_preferences(|p| p.reduced_motion = !p.reduced_motion),
        ))
        .child(toggle(
            "pref-tray",
            "Keep running in the tray",
            if s.tray_available {
                "Keep quiet-file watchers running after you close the window."
            } else {
                "This desktop does not currently have a tray host."
            },
            s.preferences.close_to_tray && s.tray_available,
            s.tray_available,
            |s| s.update_preferences(|p| p.close_to_tray = !p.close_to_tray),
        ))
        .child(toggle(
            "pref-steps",
            "Show Git steps",
            "Include successful tool calls in expanded activity runs.",
            s.preferences.show_git_steps,
            true,
            |s| s.update_preferences(|p| p.show_git_steps = !p.show_git_steps),
        ));
    let data = block("Local data")
        .child(path_row(
            "Data folder",
            s.setup
                .config_path
                .parent()
                .map_or_else(PathBuf::new, std::path::Path::to_owned),
        ))
        .child(
            row().gap(7.0).px(10.0).child(
                button(
                    "open-data",
                    "Open data folder",
                    false,
                    s.setup.config_path.parent().is_some(),
                )
                .on_press(|s: &mut State| {
                    if let Some(dir) = s.setup.config_path.parent() {
                        s.send(Request::Open(dir.to_owned()));
                    }
                }),
            ),
        );
    slide_in(
        col()
            .key("settings-desktop")
            .w_full()
            .gap(13.0)
            .pb(12.0)
            .child(controls)
            .child(data),
    )
}

fn path_row(label: &str, path: PathBuf) -> El {
    let value = path.display().to_string();
    row()
        .w_full()
        .center_y()
        .gap(5.0)
        .child(
            row_info(
                label,
                if value.is_empty() {
                    "—".into()
                } else {
                    value.clone()
                },
            )
            .grow(1.0)
            .min_w(0.0)
            .w(0.0),
        )
        .child(
            button("copy-path", "Copy path", false, !value.is_empty())
                .on_press_tx(move |_: &mut State, tx| copy(tx, value.clone())),
        )
}

fn field(key: &str, name: &str, edit: &TextEdit, accessor: fn(&mut State) -> &mut TextEdit) -> El {
    text_input(edit, BODY)
        .key(key)
        .label(name)
        .h(38.0)
        .px(10.0)
        .py(8.0)
        .radius(8.0)
        .fill(color(BG))
        .color(color(INK))
        .no_focus_ring()
        .focus_fill(color(HOVER))
        .on_edit(accessor)
}
