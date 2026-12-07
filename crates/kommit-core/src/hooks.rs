//! Installs the Stop hooks that wake a bot when a coding agent finishes.
//!
//! Claude Code reads its hook from each repository's personal
//! `.claude/settings.local.json`, which Kommit adds to `.git/info/exclude` so it
//! is never committed.
//!
//! Codex gets one user-level hook in `~/.codex/hooks.json` for every repository:
//! Codex skips project hooks in untrusted folders and asks you to review each new
//! hook in `/hooks`, so one shared hook means one review. `kommit hook` finds the
//! bot for the folder Codex was working in and ignores folders without one.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use crate::events::Trigger;
use crate::git::Repository;

/// Every hook command Kommit writes contains this, so uninstall never touches anyone else's.
const MARKER: &str = " hook --agent ";
/// Written by Kommit 0.1 and GitBot; still removed on uninstall.
const LEGACY_MARKER: &str = " auto --from-hook";
const STATUS: &str = "Kommit is committing the changes";
const ANTIGRAVITY_HOOK: &str = "kommit-stop";

/// The command a Stop hook runs. Forward slashes work in Git Bash and PowerShell.
pub fn hook_command(exe: &Path, agent: Trigger) -> String {
    format!(
        "\"{}\"{MARKER}{}",
        exe.display().to_string().replace('\\', "/"),
        agent.name()
    )
}

pub fn claude_settings_path(repo: &Path) -> PathBuf {
    repo.join(".claude").join("settings.local.json")
}

/// Adds (or replaces) Kommit's Claude Code Stop hook in the repository.
pub fn install_claude(repo: &Repository, exe: &Path) -> Result<PathBuf> {
    let path = claude_settings_path(repo.root());
    install_in(&path, &hook_command(exe, Trigger::Claude))?;
    exclude_from_git(repo, ".claude/settings.local.json")?;
    Ok(path)
}

/// Codex's user-level hooks file: `$CODEX_HOME/hooks.json`, or `~/.codex/hooks.json`.
pub fn codex_hooks_path() -> Result<PathBuf> {
    let home = match crate::config::env_value("CODEX_HOME") {
        Some(home) => PathBuf::from(home),
        None => std::env::home_dir()
            .context("Could not find your home directory.")?
            .join(".codex"),
    };
    Ok(home.join("hooks.json"))
}

/// Makes sure Codex's hooks file holds exactly Kommit's hook for `exe`. Returns
/// true when the file changed, which means Codex will ask for a review in `/hooks`.
pub fn install_codex(path: &Path, exe: &Path) -> Result<bool> {
    let command = hook_command(exe, Trigger::Codex);
    if installed_commands(path) == [command.clone()] {
        return Ok(false);
    }
    install_in(path, &command)?;
    Ok(true)
}

/// Removes Kommit's hook from Codex's hooks file. Returns how many were removed.
pub fn uninstall_codex(path: &Path) -> Result<usize> {
    uninstall_in(path)
}

/// Kommit's hook commands in Codex's hooks file.
pub fn codex_hooks(path: &Path) -> Vec<String> {
    installed_commands(path)
}

/// What `sync_codex` did to Codex's hooks file.
#[derive(Debug, PartialEq, Eq)]
pub enum CodexHook {
    /// Written or rewritten: Codex will ask for a review in `/hooks` before it runs.
    Installed,
    /// Already in place.
    Unchanged,
    /// No bot wants Codex any more, so the hook was taken out.
    Removed,
    /// No bot wants Codex and there was no hook.
    NotNeeded,
    /// Codex is not set up on this machine (no Codex folder).
    NoCodex,
}

/// Installs the shared Codex hook while any bot listens to Codex, and removes it otherwise.
pub fn sync_codex(registry: &crate::bot::Registry, exe: &Path) -> Result<CodexHook> {
    sync_codex_at(&codex_hooks_path()?, registry, exe)
}

fn sync_codex_at(path: &Path, registry: &crate::bot::Registry, exe: &Path) -> Result<CodexHook> {
    let wanted = registry.bots.iter().any(|bot| bot.triggers.codex);
    if wanted {
        if !path.parent().is_some_and(Path::exists) {
            return Ok(CodexHook::NoCodex);
        }
        return Ok(if install_codex(path, exe)? {
            CodexHook::Installed
        } else {
            CodexHook::Unchanged
        });
    }
    Ok(if uninstall_codex(path)? > 0 {
        CodexHook::Removed
    } else {
        CodexHook::NotNeeded
    })
}

/// A shared hook lets each provider send events for the actual workspace. The
/// registry decides whether Kommit listens to that provider in the repository.
pub fn sync_external(source: Trigger, registry: &crate::bot::Registry, exe: &Path) -> Result<()> {
    let enabled = registry
        .bots
        .iter()
        .any(|bot| bot.triggers.listens_to(source));
    let path = external_path(source)?;
    let command = enabled.then(|| hook_command(exe, source));
    sync_external_at(&path, source, command.as_deref())
}

pub fn external_hook_installed(source: Trigger) -> bool {
    external_path(source).is_ok_and(|path| {
        read_json(&path).is_ok_and(|settings| external_commands(&settings, source).next().is_some())
    })
}

fn external_path(source: Trigger) -> Result<PathBuf> {
    let home = std::env::home_dir().context("Could not find your home directory.")?;
    Ok(match source {
        Trigger::GrokBuild => home.join(".grok/hooks/kommit.json"),
        Trigger::Antigravity => home.join(".gemini/config/hooks.json"),
        _ => anyhow::bail!("{} has no external hook file.", source.label()),
    })
}

fn external_commands(settings: &Value, source: Trigger) -> impl Iterator<Item = &str> {
    let grok = (source == Trigger::GrokBuild)
        .then_some(settings)
        .into_iter()
        .flat_map(stop_entries);
    let antigravity = (source == Trigger::Antigravity)
        .then(|| settings[ANTIGRAVITY_HOOK]["Stop"].as_array())
        .flatten()
        .into_iter()
        .flatten();
    let marker = format!("{MARKER}{}", source.name());
    grok.chain(antigravity)
        .filter_map(|handler| handler["command"].as_str())
        .filter(move |command| command.ends_with(&marker))
}

fn sync_external_at(path: &Path, source: Trigger, command: Option<&str>) -> Result<()> {
    let mut settings = match read_json(path) {
        Ok(settings) => settings,
        Err(_) if command.is_none() => return Ok(()),
        Err(error) => return Err(error),
    };
    let installed: Vec<_> = external_commands(&settings, source).collect();
    if installed == command.as_slice() {
        return Ok(());
    }

    match source {
        Trigger::GrokBuild => {
            remove_matching_entries(&mut settings, |hook| is_for(hook, source));
            if let Some(command) = command {
                let root = settings
                    .as_object_mut()
                    .context("Grok Build hooks must be a JSON object.")?;
                let hooks = root
                    .entry("hooks")
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .context("Grok Build hooks must be a JSON object.")?;
                hooks
                    .entry("Stop")
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .context("Grok Build Stop hooks must be a JSON array.")?
                    .push(
                        json!({"hooks": [{"type": "command", "command": command, "timeout": 10}]}),
                    );
            }
        }
        Trigger::Antigravity => {
            let root = settings
                .as_object_mut()
                .context("Antigravity hooks must be a JSON object.")?;
            if let Some(command) = command {
                let definition = root
                    .entry(ANTIGRAVITY_HOOK)
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .context("The Kommit hook definition must be a JSON object.")?;
                let stop = definition
                    .entry("Stop")
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .context("Antigravity Stop hooks must be a JSON array.")?;
                stop.retain(|handler| !is_for(handler, source));
                stop.push(json!({"type": "command", "command": command, "timeout": 10}));
            } else if let Some(definition) = root
                .get_mut(ANTIGRAVITY_HOOK)
                .and_then(Value::as_object_mut)
            {
                if let Some(stop) = definition.get_mut("Stop").and_then(Value::as_array_mut) {
                    stop.retain(|handler| !is_for(handler, source));
                    if stop.is_empty() {
                        definition.remove("Stop");
                    }
                }
                if definition.is_empty() {
                    root.remove(ANTIGRAVITY_HOOK);
                }
            }
        }
        _ => unreachable!("external hook provider"),
    }
    write_json(path, &settings)
}

fn install_in(path: &Path, command: &str) -> Result<()> {
    let mut settings = read_json(path)?;
    remove_entries(&mut settings);
    settings
        .as_object_mut()
        .context("The settings file must hold a JSON object.")?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("\"hooks\" in the settings file must be an object.")?
        .entry("Stop")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .context("\"hooks.Stop\" in the settings file must be an array.")?
        .push(json!({
            "hooks": [{
                "type": "command",
                "command": command,
                "async": true,
                "timeout": 60,
                "statusMessage": STATUS
            }]
        }));
    write_json(path, &settings)
}

fn uninstall_in(path: &Path) -> Result<usize> {
    if !path.exists() {
        return Ok(0);
    }
    let mut settings = read_json(path)?;
    let removed = remove_entries(&mut settings);
    if removed > 0 {
        write_json(path, &settings)?;
    }
    Ok(removed)
}

fn installed_commands(path: &Path) -> Vec<String> {
    let Ok(settings) = read_json(path) else {
        return Vec::new();
    };
    stop_entries(&settings)
        .filter(|hook| is_ours(hook))
        .filter_map(|hook| hook["command"].as_str().map(str::to_owned))
        .collect()
}

/// Removes Kommit's Claude Code hooks from the repository. Returns how many were removed.
pub fn uninstall_claude(repo: &Path) -> Result<usize> {
    uninstall_in(&claude_settings_path(repo))
}

/// Kommit's Claude Code hook commands in the repository.
pub fn claude_hooks(repo: &Path) -> Vec<String> {
    installed_commands(&claude_settings_path(repo))
}

fn read_json(path: &Path) -> Result<Value> {
    match fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Ok(json!({})),
        Ok(text) => serde_json::from_str(text.trim_start_matches('\u{feff}')).with_context(|| {
            format!(
                "{} is not valid JSON. Fix it before installing the hook.",
                path.display()
            )
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(error) => Err(error).with_context(|| format!("Could not read {}", path.display())),
    }
}

fn write_json(path: &Path, settings: &Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // Write beside the file and rename, so a crash cannot leave half a settings file.
    let temporary = path.with_extension("json.kommit-tmp");
    fs::write(&temporary, serde_json::to_string_pretty(settings)? + "\n")?;
    fs::rename(&temporary, path).with_context(|| format!("Could not write {}", path.display()))
}

fn stop_entries(settings: &Value) -> impl Iterator<Item = &Value> {
    settings["hooks"]["Stop"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|group| group["hooks"].as_array())
        .flatten()
}

fn is_ours(hook: &Value) -> bool {
    hook["command"]
        .as_str()
        .is_some_and(|command| command.contains(MARKER) || command.contains(LEGACY_MARKER))
}

fn is_for(hook: &Value, source: Trigger) -> bool {
    hook["command"].as_str().is_some_and(|command| {
        command
            .split_once(MARKER)
            .is_some_and(|(_, agent)| agent == source.name())
    })
}

/// Removes Kommit's Stop hooks and any groups left empty. Returns how many were removed.
fn remove_entries(settings: &mut Value) -> usize {
    remove_matching_entries(settings, is_ours)
}

fn remove_matching_entries(settings: &mut Value, matches: impl Fn(&Value) -> bool) -> usize {
    let Some(groups) = settings
        .get_mut("hooks")
        .and_then(|hooks| hooks.get_mut("Stop"))
        .and_then(Value::as_array_mut)
    else {
        return 0;
    };
    let mut removed = 0;
    groups.retain_mut(|group| {
        if let Some(hooks) = group.get_mut("hooks").and_then(Value::as_array_mut) {
            let before = hooks.len();
            hooks.retain(|hook| !matches(hook));
            removed += before - hooks.len();
            return before == 0 || !hooks.is_empty();
        }
        true
    });
    if groups.is_empty()
        && let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut)
    {
        hooks.remove("Stop");
        if hooks.is_empty()
            && let Some(settings) = settings.as_object_mut()
        {
            settings.remove("hooks");
        }
    }
    removed
}

/// Keeps a personal file out of commits. Uses the shared Git directory, which
/// is where Git reads `info/exclude` from in linked worktrees too (#9).
fn exclude_from_git(repo: &Repository, pattern: &str) -> Result<()> {
    if repo.check_ignored(pattern)? {
        return Ok(());
    }
    let exclude = repo.common_dir()?.join("info").join("exclude");
    if let Some(parent) = exclude.parent() {
        fs::create_dir_all(parent)?;
    }
    let existing = fs::read_to_string(&exclude).unwrap_or_default();
    ensure!(
        !existing.contains('\0'),
        "{} looks corrupted.",
        exclude.display()
    );
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&exclude)?;
    if !existing.is_empty() && !existing.ends_with('\n') {
        writeln!(file)?;
    }
    writeln!(file, "{pattern}")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::{claude_hooks, install_claude, remove_entries, stop_entries, uninstall_claude};
    use crate::git::Repository;
    use crate::testing::TempRepo;

    #[test]
    fn removes_only_kommit_hooks_including_legacy_ones() {
        let mut settings = json!({
            "permissions": {"allow": ["Bash(ls)"]},
            "hooks": {"Stop": [
                {"hooks": [{"type": "command", "command": "other"}]},
                {"hooks": [{"type": "command", "command": "\"C:/bin/kommit.exe\" auto --from-hook --push"}]},
                {"hooks": [{"type": "command", "command": "\"C:/bin/kommit.exe\" hook --agent claude"}]}
            ]}
        });
        assert_eq!(remove_entries(&mut settings), 2);
        assert_eq!(stop_entries(&settings).count(), 1);
        assert_eq!(settings["permissions"]["allow"][0], "Bash(ls)");
        assert_eq!(remove_entries(&mut settings), 0);
    }

    #[test]
    fn codex_hook_is_shared_and_only_rewritten_when_it_changes() {
        let dir = crate::testing::TempDir::new();
        let path = dir.path().join("hooks.json");
        std::fs::write(
            &path,
            r#"{"description":"mine","hooks":{"Stop":[{"hooks":[{"type":"command","command":"notify"}]}]}}"#,
        )
        .unwrap();
        let exe = Path::new("C:/bin/kommit.exe");
        assert!(super::install_codex(&path, exe).unwrap());
        assert!(
            !super::install_codex(&path, exe).unwrap(),
            "unchanged hook keeps its review"
        );
        assert_eq!(
            super::codex_hooks(&path),
            ["\"C:/bin/kommit.exe\" hook --agent codex"]
        );
        assert!(super::install_codex(&path, Path::new("D:/new/kommit.exe")).unwrap());
        assert_eq!(super::codex_hooks(&path).len(), 1);
        assert_eq!(super::uninstall_codex(&path).unwrap(), 1);
        let left: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(left["description"], "mine");
        assert_eq!(left["hooks"]["Stop"][0]["hooks"][0]["command"], "notify");
    }

    #[test]
    fn codex_hook_follows_the_bots() {
        use super::{CodexHook, sync_codex_at};
        let home_dir = crate::testing::TempDir::new();
        let home = crate::bot::Home::at(home_dir.path());
        let path = home_dir.path().join("codex").join("hooks.json");
        let exe = Path::new("C:/bin/kommit.exe");
        let mut registry = crate::bot::Registry::load(&home).unwrap();
        assert_eq!(
            sync_codex_at(&path, &registry, exe).unwrap(),
            CodexHook::NotNeeded
        );
        let repo = TempRepo::new();
        registry.add(&repo.path, None).unwrap();
        assert_eq!(
            sync_codex_at(&path, &registry, exe).unwrap(),
            CodexHook::NoCodex
        );
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        assert_eq!(
            sync_codex_at(&path, &registry, exe).unwrap(),
            CodexHook::Installed
        );
        assert_eq!(
            sync_codex_at(&path, &registry, exe).unwrap(),
            CodexHook::Unchanged
        );
        registry.bots[0].triggers.codex = false;
        assert_eq!(
            sync_codex_at(&path, &registry, exe).unwrap(),
            CodexHook::Removed
        );
    }

    #[test]
    fn external_hooks_preserve_other_hooks_and_remove_only_kommit() {
        use super::{external_commands, hook_command, read_json, sync_external_at};
        use crate::events::Trigger;
        use crate::testing::TempDir;

        let dir = TempDir::new();
        let grok =
            json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "notify"}]}]}});
        let antigravity =
            json!({"local-check": {"Stop": [{"type": "command", "command": "notify"}]}});
        for (source, original) in [
            (Trigger::GrokBuild, grok),
            (Trigger::Antigravity, antigravity),
        ] {
            let path = dir.path().join(format!("{}.json", source.name()));
            super::write_json(&path, &original).unwrap();
            let command = hook_command(Path::new("C:/bin/kommit.exe"), source);
            sync_external_at(&path, source, Some(&command)).unwrap();
            sync_external_at(&path, source, Some(&command)).unwrap();
            let settings = read_json(&path).unwrap();
            assert_eq!(
                external_commands(&settings, source).collect::<Vec<_>>(),
                [&command]
            );
            sync_external_at(&path, source, None).unwrap();
            assert_eq!(read_json(&path).unwrap(), original);
        }
    }

    #[test]
    fn installs_once_and_ignores_the_file_in_a_linked_worktree() {
        let main = TempRepo::new();
        main.write("a.txt", "a\n");
        main.git(&["add", "a.txt"]);
        main.git(&["commit", "-qm", "init"]);
        let worktree = main.path.with_extension("wt");
        main.git(&[
            "worktree",
            "add",
            "-q",
            worktree.to_str().unwrap(),
            "-b",
            "wt",
        ]);
        let repo = Repository::discover(&worktree).unwrap();
        let exe = Path::new("C:\\bin\\kommit.exe");
        install_claude(&repo, exe).unwrap();
        install_claude(&repo, exe).unwrap();
        assert_eq!(
            claude_hooks(repo.root()),
            ["\"C:/bin/kommit.exe\" hook --agent claude"]
        );
        let status = std::process::Command::new("git")
            .current_dir(&worktree)
            .args(["status", "--porcelain"])
            .output()
            .unwrap();
        assert!(String::from_utf8_lossy(&status.stdout).trim().is_empty());
        assert_eq!(uninstall_claude(repo.root()).unwrap(), 1);
        assert!(claude_hooks(repo.root()).is_empty());
        let _ = std::fs::remove_dir_all(&worktree);
    }
}
