# GitBot

GitBot is a terminal chat for Git. It runs Git locally and uses a hosted model for chat, commit subjects, and pull request drafts.

## Run it

Install Rust and Git, then build GitBot from this folder.

```powershell
cargo install --path .
```

Open a shell in the repository you want to work on and run `gitbot`. The terminal chat keeps the input at the bottom, with the branch, model, context, and tool count in the footer.

Use ↑ and ↓ to recall input and Page Up or Page Down to scroll the transcript. Type `/help` for commands or `/about` for the GIT BOT banner. Run `gitbot --plain` for line-oriented chat. GitBot also uses line mode when input or output is redirected.

Press Ctrl+C to clear the input. Press it again within two seconds to exit.

## Connect a provider

GitBot uses the streaming Chat Completions endpoint of an OpenAI-compatible API. Create a starter file with `gitbot config init`, then edit `~/.gitbot/config.toml`.

```toml
model = "your-provider-model-id"
base_url = "https://api.openai.com/v1"
api_key = "your-provider-api-key"
context = "status"
```

Use `api_key` in your personal config or set `GITBOT_API_KEY` in the shell you use to launch GitBot. A key in TOML is stored as plain text. GitBot appends `/chat/completions` to the base URL, which defaults to `https://api.openai.com/v1`.

Use `gitbot --config <file>` to select a different file. `GITBOT_MODEL`, `GITBOT_BASE_URL`, `GITBOT_API_KEY`, and `GITBOT_CONTEXT` override values from the selected file. Run `gitbot config` or type `/config` to check the active settings and the API key source.

The system prompt lives in [src/chat/prompt.rs](src/chat/prompt.rs), with instructions for chat, commit subjects, and pull request drafts.

## Work in a repository

| Command | What it does |
| --- | --- |
| `/status`, `/log` | Inspect the local repository without an API call |
| `/diff staged`, `/diff working` | Show the local staged diff or unstaged changes to tracked files |
| `/commit` | Draft a subject from staged changes, show the files, and ask before committing |
| `/pr main` | Preview a PR title and description from committed changes against `main` |
| `/tools` | List the Git tools available in the current chat context |
| `/context off` | Chat without attaching repository data or enabling Git tools |
| `/context staged`, `/context working` | Attach the selected local diff to each chat request |
| `/context repo` | Enable on-demand inspection of staged, working, and committed changes |
| `/clear`, `/exit` | Clear the current conversation and input history, or close GitBot |

`gitbot status`, `gitbot tools`, `gitbot commit`, and `gitbot pr --preview --base main` run directly from the shell.

In the default `status` context, GitBot sends branch status and changed filenames with the request. A tool-capable model can also request branch lists and recent commit subjects. The `staged` and `working` modes add access to the selected diff. The `repo` mode also enables reading commit patches and comparing branches.

Git tools only inspect the local repository. GitBot sends their results to the configured model as needed and limits the number of tool calls and the size of each result. GitBot keeps up to six recent chat exchanges in memory, and switching context starts a new conversation. Commit and PR drafts send their respective diffs. The `/commit` command asks for confirmation before committing.

## Source layout

| Module | Responsibility |
| --- | --- |
| `src/cli/` | Command-line arguments, interactive sessions, and terminal output |
| `src/chat/` | System prompts and coordination between the model and tools |
| `src/config/` | Configuration and chat context settings |
| `src/git/` | Git operations and subprocess execution |
| `src/model/` | Chat Completions transport, messages, and streamed replies |
| `src/tools/` | Tool definitions, argument validation, and context permissions |
