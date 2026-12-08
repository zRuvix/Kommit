# Contributing to Kommit

Bug reports, documentation fixes, and code contributions are welcome. For a bug report, include your OS, Kommit version, the trigger or command involved, and the steps to reproduce it. Use a sample repository and redact credentials, private diffs, and agent transcripts from logs or screenshots.

## Develop locally

Install Git and a recent stable Rust toolchain. On Windows, use the MSVC Rust toolchain with the Visual Studio C++ Build Tools and Windows SDK.

| Area | Location |
| --- | --- |
| Bot engine, Git operations, model calls, and agent hooks | [`crates/kommit-core`](crates/kommit-core) |
| CLI and hook entry points | [`crates/kommit-cli`](crates/kommit-cli) |
| Native Rune desktop app | [`app/src-rune`](app/src-rune) |
| Legacy Tauri app and React frontend | [`app/src-tauri`](app/src-tauri) and [`app/src`](app/src) |

Use a disposable Git repository and set `KOMMIT_HOME` to a separate directory when testing bot registration or automation. The Rust test suite uses temporary repositories and a local mock model server. You can run it without provider credentials.

## Run checks

Run these checks from the repository root.

```sh
cargo fmt --check -p kommit-core -p kommit -p kommit-desktop
cargo test --locked -p kommit-core -p kommit -p kommit-desktop --all-targets
cargo clippy --locked -p kommit-core -p kommit -p kommit-desktop --all-targets -- -D warnings
```

For changes to the legacy frontend, install Node.js and npm, then run `npm ci` and `npm run build` from `app/`.

## Work on the desktop app

Use [Rune](https://github.com/anomalyco/rune) for new desktop UI and follow the [desktop guidelines](app/AGENTS.md). Keep Rune and the workspace patches on the same Git revision. Review layout changes at the default window size and at 760 × 520. Check keyboard focus and reduced motion when changing interactions or animation.

From the repository root, capture the Activity screen with sample data.

```sh
cargo run --locked -p kommit-desktop -- --scene activity --at 1 --scale 1 --size 1110x760 --snap target/kommit-activity.png
```

The other sample scenes include `bots`, `agents`, `appearance`, and `changes`. The shared logo source is [`app/src-tauri/icon.svg`](app/src-tauri/icon.svg). If it changes, run `npm exec -- tauri icon src-tauri/icon.svg --output ../target/tauri-icons` from `app/` and refresh the existing bundle icons from the output.

## Open a pull request

Describe the user-visible change and which checks you ran, and add a line under `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md). Include before-and-after screenshots for visual changes. For behavior changes, cover the normal entry point and add a regression test when existing tests miss it.

Kommit is distributed under the [MIT License](LICENSE).
