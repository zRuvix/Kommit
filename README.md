# Kommit

<img src="app/src-tauri/icon.svg" width="88" height="88" alt="Kommit's folded-ribbon K logo">

Kommit turns the changes from a coding session into Git commits. Add a bot to a repository and choose when it should run. The bot inspects the changes, groups related edits, and writes commit messages using your configured model. Review the activity in the desktop app or from the CLI.

[Quick start](#quick-start) · [Desktop app](#desktop-app) · [Coding agents](#coding-agents) · [Project documents](#project-documents-and-changelogs) · [Contributing](CONTRIBUTING.md) · [MIT License](LICENSE)

![Kommit desktop activity showing recent runs and repository bots](docs/images/desktop.png)

## Quick start

1. Install Git and a recent stable Rust toolchain. Run these commands from the Kommit repository root.

   ```sh
   cargo install --locked --path crates/kommit-cli
   kommit config init
   ```

2. Edit `~/.kommit/config.toml` and set `model` to an ID from an OpenAI-compatible provider that supports tool calling. Set `base_url` to the provider's API base and provide the API key through `KOMMIT_API_KEY` or the local config file. Run `kommit config` to check which settings are in use. The [example config](config.example.toml) lists the available fields.

3. In a Git repository you want to manage, add a bot, commit the pending changes, and review its log.

   ```sh
   kommit bot add --name my-project
   kommit run my-project
   kommit logs my-project
   ```

   Adding a bot sets up Claude Code and Codex hooks. Pushing starts off. To enable it later, run `kommit bot set my-project --push true`.

## Desktop app

After installing the CLI, launch the native Rune app from the Kommit repository root.

```sh
cargo run --locked -p kommit-desktop
```

- Choose **New bot** to add a repository.
- Open **Activity** to search run history, read errors, and view staged or working-tree diffs.
- Open **Settings** to run a bot manually, pause automation, enable coding agents, change its blob avatar, or set reduced motion and tray behavior.

Press **Ctrl+N** to add a bot, **Ctrl+F** to search activity, or **Ctrl+,** to open Settings. On macOS, use **Command** in place of **Ctrl**. For a release build, run `cargo build --locked --release -p kommit-desktop`.

## Coding agents

Configure triggers for each bot in **Settings → Coding agents** or with `kommit bot set`. Claude Code and Codex are enabled for new bots. T3 Code, Grok Build, and Antigravity are opt-in.

| Agent | Setup |
| --- | --- |
| Claude Code | Kommit writes a repository-local Stop hook in `.claude/settings.local.json`. |
| Codex | Kommit writes a shared Stop hook in `~/.codex/hooks.json`. Open `/hooks` in Codex to review and trust it. |
| T3 Code | Enable `--t3 true` and register the checkout with the local T3 Code host. Keep the desktop app or `kommit watch-t3` running. Register linked worktrees individually. [T3 Code host CLI](https://t3.codes/docs/outside-agents) |
| Grok Build terminal | Enable `--grok true` to install the shared hook at `~/.grok/hooks/kommit.json`. [Terminal hooks](https://docs.grok.com/build/features/hooks) |
| Grok Build Agents Window | Enable `--grok true` and add a Stop command hook for `kommit hook --agent grok-build` in the workspace's `.cursor/hooks.json`. Use the full path to `kommit` if the app needs it. [Agents Window hooks](https://docs.grok.com/build/agents-window/hooks) |
| Antigravity | Enable `--antigravity true` to install the shared hook at `~/.gemini/config/hooks.json`. Kommit runs after a successful stop once background work finishes. [Antigravity hooks](https://antigravity.google/docs/hooks/) |

## Project documents and changelogs

`kommit docs` writes the files a repository is expected to have. The configured model reads the repository with read-only tools and drafts each file from what it finds, leaving `<!-- TODO -->` comments where the repository doesn't say. Add `--template` to write a starter without the model.

```sh
kommit docs readme contributing
kommit docs all --template
kommit docs changelog --print
```

| Document | File |
| --- | --- |
| `readme` | `README.md` |
| `contributing` | `CONTRIBUTING.md` |
| `changelog` | `CHANGELOG.md`, in the [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) format, drafted from Git history |
| `code-of-conduct` | `CODE_OF_CONDUCT.md` |
| `security` | `SECURITY.md` |
| `pr-template` | `.github/pull_request_template.md` |

Existing files are skipped. Pass `--force` to have the model revise one, or `--dir` to target another repository. Kommit writes the files but doesn't commit them, so review them first.

A bot can also keep the changelog current. Turn on **Write changelog entries** in Settings, or run `kommit bot set my-project --changelog true`. Before each user-facing commit, the bot adds one line under `## [Unreleased]` in the right section (Added, Changed, Deprecated, Removed, Fixed, or Security) and commits it with the change. It skips tests, refactors, and other internal chores, and creates `CHANGELOG.md` if the repository has none.

## CLI reference

Use a bot's name or ID in CLI commands.

| Command | What it does |
| --- | --- |
| `kommit bot list` | List registered bots. |
| `kommit bot show my-project` | Show a bot's settings, hooks, and log path. |
| `kommit bot set my-project --paused true` | Pause automation for one bot. See `kommit bot set --help` for other settings. |
| `kommit bot set my-project --changelog true` | Add a CHANGELOG.md entry to each user-facing commit. |
| `kommit docs all` | Write README, CONTRIBUTING, CHANGELOG, and the other project documents. |
| `kommit bot remove my-project` | Remove the bot and its hooks. Its activity log stays on disk. |
| `kommit watch my-project` | Commit after the working tree has been quiet for the bot's configured interval. The default quiet period is two minutes. |

## Git and model access

Kommit runs Git on your machine. The configured model provider receives Git context, requested diffs, and the last prompt and agent reply when the integration supplies them. Bot settings are stored in `~/.kommit/bots.json`, and each bot's activity log is in `~/.kommit/bots/<id>/events.jsonl`. Set `KOMMIT_HOME` to use a different location.

A bot can inspect, stage, unstage, and commit changes, and add CHANGELOG.md entries when that setting is on. When push is enabled, Kommit pushes the checked-out branch after it commits. It skips runs on a detached HEAD or during a merge or rebase and blocks commits of known secret file patterns such as `.env` and private keys.

## Contributing

The Rust engine is in [`crates/kommit-core`](crates/kommit-core), the CLI is in [`crates/kommit-cli`](crates/kommit-cli), and the current desktop app is in [`app/src-rune`](app/src-rune). The [contribution guide](CONTRIBUTING.md) covers setup, tests, and desktop snapshots.

Kommit is available under the [MIT License](LICENSE).
