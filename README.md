# Kommit

Kommit is a Git agent for your terminal. Ask for an outcome, such as "commit my changes in logical groups" or "put this work on a new branch and push it", and it inspects the repository, runs the Git steps itself, and reports what it did. It runs Git locally and uses a hosted model through an OpenAI-compatible API.

## Run it

Install Rust and Git, then build Kommit from this folder.

```powershell
cargo install --path .
```

Open a shell in the repository you want to work on and run `kommit`. The terminal chat keeps the input at the bottom, with the branch, model, context, and tool count in the footer.

Use ↑ and ↓ to recall input and Page Up or Page Down to scroll the transcript. Type `/help` for commands or `/about` for the KOMMIT banner. Run `kommit --plain` for line-oriented chat. Kommit also uses line mode when input or output is redirected.

Press Ctrl+C to clear the input. Press it again within two seconds to exit.

Chat replies and pull request previews render Markdown headings, emphasis, and code directly in the terminal.

## Connect a provider

Kommit uses the streaming Chat Completions endpoint of an OpenAI-compatible API. Create a starter file with `kommit config init`, then edit `~/.kommit/config.toml`.

```toml
model = "your-provider-model-id"
base_url = "https://api.openai.com/v1"
api_key = "your-provider-api-key"
context = "status"
approval = "auto"
```

Use `api_key` in your personal config or set `KOMMIT_API_KEY` in the shell you use to launch Kommit. A key in TOML is stored as plain text. Kommit appends `/chat/completions` to the base URL, which defaults to `https://api.openai.com/v1`.

Use `kommit --config <file>` to select a different file. `KOMMIT_MODEL`, `KOMMIT_BASE_URL`, `KOMMIT_API_KEY`, `KOMMIT_CONTEXT`, and `KOMMIT_APPROVAL` override values from the selected file. Run `kommit config` or type `/config` to check the active settings and the API key source.

The system prompt lives in [src/chat/prompt.rs](src/chat/prompt.rs), with instructions for chat, Git plans, commit subjects, and pull request drafts.

## Work in a repository

| Command | What it does |
| --- | --- |
| `/status`, `/log` | Inspect the local repository without an API call |
| `/diff staged`, `/diff working` | Show the local staged diff or unstaged changes to tracked files |
| `/plan [goal]` | Inspect the repository and draft a Git workflow without changing anything |
| `/approval auto`, `/approval ask`, `/approval read-only` | Choose what Kommit may change on its own |
| `/commit` | Draft a subject from staged changes, show the files, and ask before committing |
| `/pr main` | Preview a PR title and description from committed changes against `main` |
| `/tools` | List the Git tools available in the current chat context |
| `/context off` | Chat without attaching repository data or enabling Git tools |
| `/context staged`, `/context working` | Attach the selected local diff to each chat request |
| `/context repo` | Enable on-demand inspection of staged, working, and committed changes |
| `/clear`, `/exit` | Clear the current conversation and input history, or close Kommit |

`kommit status`, `kommit tools`, `kommit commit`, and `kommit pr --preview --base main` run directly from the shell.

Type a request in plain words to have Kommit do the work, for example `split these changes into logical commits` or `create a branch for this and push it`. Use `/plan` with the same request to see the steps first without running them.

## What Kommit may change

| Approval | Behavior |
| --- | --- |
| `auto` (default) | Stages, unstages, commits, creates and switches branches, stashes, and sets remotes directly. Asks before `fetch`, `pull`, `push`, creating a GitHub repository, and opening a pull request. |
| `ask` | Asks before every change to the repository. |
| `read-only` | Only inspects, and gives you commands to run. |

With the [GitHub CLI](https://cli.github.com) installed and signed in (`gh auth login`), Kommit can also create a GitHub repository from the current folder and push it, add or change remotes, change the repository's visibility, description, homepage, default branch, and topics, list and inspect pull requests, open a pull request for the current branch, and list, publish, and upload files to releases. It uses your `gh` sign-in and never sees a token. Creating or editing a repository, opening a pull request, and publishing a release or uploading to one count as remote actions, so in `auto` mode Kommit asks first. New repositories are private unless you ask for public. The GitHub tools are hidden when `gh` is not installed.

Kommit never discards work. Resetting, restoring files, deleting branches, force-pushing, and rewriting history are not available as tools; Kommit gives you the command and explains what it destroys instead. Pull is fast-forward only, push never forces, and Git runs without prompts, so a push that needs credentials fails instead of hanging. Each change Kommit runs appears in the transcript as `> tool  arguments`.

In the default `status` context, Kommit attaches branch state, local upstream counts, active Git operations, and changed filenames to each request, and the model can read staged and working diffs, files in the working tree, commits, branches, and branch comparisons on demand. The `staged` and `working` modes attach that diff instead and restrict diff inspection to that scope. `repo` behaves like `status`. `off` sends no repository data and disables all tools.

Git tools run against the local repository only. Kommit sends their results to the configured model as needed and limits the number of tool calls and the size of each result. A single request can take up to 24 model turns, and Kommit stops early if the model repeats a failing call. Transient provider errors are retried before any output streams. Kommit keeps up to twelve recent exchanges within a 48 KiB history budget, including a list of the tools each turn ran, and switching context starts a new conversation. Commit and PR drafts send their respective diffs. The `/commit` command asks for confirmation before committing.

## Commit automatically

Kommit can commit, and optionally push, on its own after each Claude Code response, or whenever a project goes quiet.

### After each Claude Code response

Run this once in the project:

```powershell
kommit hook install --push
```

This adds a `Stop` hook to the project's `.claude/settings.local.json`, which is personal and kept out of Git. Leave out `--push` to commit without pushing. Each time Claude finishes a response, the hook returns at once and a background Kommit run:

1. does nothing if the working tree is clean, so idle responses cost no model call;
2. reads the status and diffs, groups the changes into logical commits in your repository's style, and uses your last prompt and Claude's final message to explain why;
3. pushes the current branch if you installed with `--push`.

Use `kommit hook status` to check the hook and see recent runs, and `kommit hook uninstall` to remove it. Runs are logged to `.git/kommit/auto.log`.

### Any project, without Claude Code

```powershell
kommit watch --push
```

This checks every 15 seconds and commits once no changed file has been edited for 2 minutes. Adjust with `--interval` and `--quiet`, or run `kommit auto --push` yourself for a single pass.

### Guardrails for automatic runs

- An automatic run can only inspect, stage, unstage, commit, and push. It cannot switch branches, stash, pull, force anything, or touch GitHub settings, releases, or pull requests.
- It commits on the branch you are on and skips the run during a merge, rebase, or similar operation, or on a detached HEAD.
- Kommit refuses to commit files that look like secrets in any mode, such as `.env`, private keys, `.npmrc`, and `credentials.json`. Example and template files like `.env.example` are allowed.
- A lock keeps two runs from overlapping. Changes that arrive during a run are committed by a follow-up pass.
- A failed push is logged and not retried. Pushing uses your normal Git credentials without prompting.
- Your last prompt and Claude's final message are sent to your configured model provider along with the diff.

## Source layout

| Module | Responsibility |
| --- | --- |
| `src/cli/` | Command-line arguments, interactive sessions, and terminal output |
| `src/chat/` | System prompts and coordination between the model and tools |
| `src/config/` | Configuration and chat context settings |
| `src/git/` | Git operations and subprocess execution |
| `src/model/` | Chat Completions transport, messages, and streamed replies |
| `src/tools/` | Tool definitions, argument validation, and context permissions |
