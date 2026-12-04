# Kommit

Kommit runs bots that commit your work for you. A bot watches one repository. When Claude Code or Codex finishes a response there, the bot reads the changes and the agent's final answer, groups the changes into logical commits in your repository's style, and pushes if you switched that on. Every step goes into the bot's activity log.

Kommit runs Git locally and uses a hosted model through an OpenAI-compatible API to read diffs and write commit messages.

## Install

Install Rust and Git, then build Kommit from this folder:

```powershell
cargo install --path crates/kommit-cli
```

## Connect a model provider

Create a starter file with `kommit config init`, then edit `~/.kommit/config.toml`:

```toml
model = "your-provider-model-id"
base_url = "https://api.openai.com/v1"
api_key = "your-provider-api-key"
```

The model must support tool calling. `KOMMIT_MODEL`, `KOMMIT_BASE_URL`, and `KOMMIT_API_KEY` override the file. A key in TOML is stored as plain text. Run `kommit config` to check the settings.

## Add a bot

In the repository you want committed:

```powershell
kommit bot add --push
```

This registers a bot named after the folder and adds a Claude Code `Stop` hook to the repository's `.claude/settings.local.json`, which is personal and kept out of Git. Leave out `--push` to commit without pushing.

Each time Claude Code finishes a response, the hook returns at once and the bot runs in the background, with no window:

1. If nothing changed, it does nothing, so idle responses cost no model call.
2. It reads the status and diffs, commits the changes in logical groups, and uses your last prompt and the agent's final answer to explain why.
3. If push is on, Kommit pushes the checked-out branch.

Codex gets one shared hook in `~/.codex/hooks.json` for all your bots, added the first time a bot listens to Codex. Codex runs a new hook only after you approve it once: open Codex, type `/hooks`, and trust the Kommit Stop hook.

## The desktop app

The app in `app/` shows your bots in a sidebar, each as an animated blob whose face shows how it's doing: thinking while it commits, happy after a commit, worried after a failure, asleep when paused. Pick a bot to see its switches and a live timeline of its runs: what triggered each run, the agent's final answer, the commits, and the push. Click a bot's blob to change its shape and color.

The app also runs bots set to commit when files go quiet. Closing the window keeps it running in the tray; quit from the tray icon.

Install Node.js, then run it from `app/`:

```powershell
npm install
npx tauri dev
```

`npx tauri build` makes an installer. The app needs the `kommit` command installed, because the hooks it writes call it.

## Manage bots

| Command | What it does |
| --- | --- |
| `kommit bot list` | List bots |
| `kommit bot show <bot>` | Show a bot's settings, hook, and log file |
| `kommit bot set <bot> --push on` | Change settings: `--push`, `--claude`, `--codex`, `--quiet`, `--quiet-secs`, `--paused`, `--name` |
| `kommit bot remove <bot>` | Remove the bot and its hook (its log stays) |
| `kommit run <bot>` | Run the bot now and print each step |
| `kommit logs <bot>` | Show recent activity |
| `kommit watch <bot>` | Commit whenever the files have been quiet for the bot's quiet period (default 2 minutes) |

A bot is named by its id or its name.

## Where Kommit keeps things

| Path | Contents |
| --- | --- |
| `~/.kommit/config.toml` | Model provider settings |
| `~/.kommit/bots.json` | The bot list and each bot's settings |
| `~/.kommit/bots/<id>/events.jsonl` | The bot's activity, one JSON event per line |

Set `KOMMIT_HOME` to use a different folder.

Each event has `at` (UTC time), `ms`, `run` (groups one run's events), and `type`: `run_started` (with `trigger`, `branch`, and the agent's `request` and `agent_message`), `tool`, `tool_failed`, `commit`, `push`, `report`, `skipped`, or `run_finished` (with `status`: `committed`, `nothing`, or `failed`).

## Guardrails

- A bot can only inspect, stage, unstage, and commit. Kommit itself pushes afterwards, and only the checked-out branch. Bots cannot switch branches, stash, pull, force anything, or rewrite history.
- A run is skipped during a merge, rebase, or similar operation, or on a detached HEAD.
- Kommit refuses to commit files that look like secrets, such as `.env`, private keys, `.npmrc`, and `credentials.json`. Example and template files like `.env.example` are allowed.
- A lock keeps two runs of one bot from overlapping. Edits made during a run get a follow-up pass.
- A failed commit or push marks the run as failed, and `kommit run` exits with an error. A failed push is not retried. Git runs without prompts, so a push that needs credentials fails instead of hanging.
- Your last prompt, the agent's final answer, and the diffs are sent to your configured model provider.

## Source layout

| Crate | Responsibility |
| --- | --- |
| `crates/kommit-core` | The bot engine: bot list, runs, event log, hooks, Git operations, and the model client |
| `crates/kommit-cli` | The `kommit` command |
| `app/` | The desktop app: React and Vite in `src/`, the Tauri shell in `src-tauri/` |
