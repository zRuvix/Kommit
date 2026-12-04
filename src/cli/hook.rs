//! Registers `kommit auto` as a Claude Code Stop hook for one project, in
//! `.claude/settings.local.json` so the setting stays personal and uncommitted.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use crate::git::Repository;

/// Every hook command Kommit writes contains this, so uninstall never touches anyone else's.
const MARKER: &str = " auto --from-hook";
const STATUS: &str = "Kommit is committing the changes";

pub fn install(push: bool, config: Option<&Path>) -> Result<String> {
    let repo = Repository::discover(&std::env::current_dir()?)?;
    let path = settings_path(&repo);
    let mut settings = read_settings(&path)?;
    remove_entries(&mut settings);

    let exe = std::env::current_exe()?;
    // Hooks run in Git Bash by default on Windows; forward slashes work there and in PowerShell.
    let mut command = format!("\"{}\"", exe.display().to_string().replace('\\', "/"));
    if let Some(config) = config {
        let config = std::path::absolute(config)?;
        command.push_str(&format!(
            " --config \"{}\"",
            config.display().to_string().replace('\\', "/")
        ));
    }
    command.push_str(" auto --from-hook");
    if push {
        command.push_str(" --push");
    }
    let stop = settings
        .as_object_mut()
        .context("The settings file must hold a JSON object.")?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("\"hooks\" in the settings file must be an object.")?
        .entry("Stop")
        .or_insert_with(|| json!([]));
    stop.as_array_mut()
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
    write_settings(&path, &settings)?;
    exclude_from_git(&repo)?;
    Ok(format!(
        "Claude Code will run Kommit after each response in {} and {}.\nHook written to {}\nKommit logs to {}",
        repo.root().display(),
        if push {
            "commit and push the changes"
        } else {
            "commit the changes"
        },
        path.display(),
        repo.git_dir()?.join("kommit").join("auto.log").display()
    ))
}

pub fn uninstall() -> Result<String> {
    let repo = Repository::discover(&std::env::current_dir()?)?;
    let path = settings_path(&repo);
    if !path.exists() {
        return Ok("No Kommit hook is installed for this project.".into());
    }
    let mut settings = read_settings(&path)?;
    if remove_entries(&mut settings) == 0 {
        return Ok("No Kommit hook is installed for this project.".into());
    }
    write_settings(&path, &settings)?;
    Ok(format!("Removed the Kommit hook from {}", path.display()))
}

pub fn status() -> Result<String> {
    let repo = Repository::discover(&std::env::current_dir()?)?;
    let path = settings_path(&repo);
    let settings = if path.exists() {
        read_settings(&path)?
    } else {
        json!({})
    };
    let commands: Vec<String> = stop_entries(&settings)
        .filter(|hook| is_ours(hook))
        .filter_map(|hook| hook["command"].as_str().map(str::to_owned))
        .collect();
    let log = repo.git_dir()?.join("kommit").join("auto.log");
    let mut report = match commands.as_slice() {
        [] => "Not installed. Run kommit hook install --push to enable it.".to_owned(),
        [command, ..] => format!(
            "Installed in {}\n{}  {}",
            path.display(),
            if command.contains("--push") {
                "Commits and pushes"
            } else {
                "Commits only"
            },
            command
        ),
    };
    if let Ok(text) = fs::read_to_string(&log) {
        report.push_str(&format!("\n\nRecent activity ({}):", log.display()));
        let lines: Vec<&str> = text.lines().collect();
        for line in &lines[lines.len().saturating_sub(15)..] {
            report.push_str("\n  ");
            report.push_str(line);
        }
    }
    Ok(report)
}

fn settings_path(repo: &Repository) -> PathBuf {
    repo.root().join(".claude").join("settings.local.json")
}

fn read_settings(path: &Path) -> Result<Value> {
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

fn write_settings(path: &Path, settings: &Value) -> Result<()> {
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
        .is_some_and(|command| command.contains(MARKER))
}

/// Removes Kommit's Stop hooks and any groups left empty. Returns how many were removed.
fn remove_entries(settings: &mut Value) -> usize {
    let Some(groups) = settings
        .get_mut("hooks")
        .and_then(|hooks| hooks.get_mut("Stop"))
        .and_then(Value::as_array_mut)
    else {
        return 0;
    };
    let mut removed = 0;
    for group in groups.iter_mut() {
        if let Some(hooks) = group.get_mut("hooks").and_then(Value::as_array_mut) {
            let before = hooks.len();
            hooks.retain(|hook| !is_ours(hook));
            removed += before - hooks.len();
        }
    }
    groups.retain(|group| {
        group["hooks"]
            .as_array()
            .is_none_or(|hooks| !hooks.is_empty())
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

/// Keeps the personal settings file out of commits, including Kommit's own.
fn exclude_from_git(repo: &Repository) -> Result<()> {
    let ignored = repo.check_ignored(".claude/settings.local.json")?;
    if ignored {
        return Ok(());
    }
    let exclude = repo.git_dir()?.join("info").join("exclude");
    if let Some(parent) = exclude.parent() {
        fs::create_dir_all(parent)?;
    }
    let existing = fs::read_to_string(&exclude).unwrap_or_default();
    ensure!(
        !existing.contains("\0"),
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
    writeln!(file, ".claude/settings.local.json")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{remove_entries, stop_entries};

    #[test]
    fn removes_only_kommit_hooks() {
        let mut settings = json!({
            "permissions": {"allow": ["Bash(ls)"]},
            "hooks": {"Stop": [
                {"hooks": [{"type": "command", "command": "other"}]},
                {"hooks": [{"type": "command", "command": "\"C:/bin/kommit.exe\" auto --from-hook --push"}]}
            ]}
        });
        assert_eq!(remove_entries(&mut settings), 1);
        assert_eq!(stop_entries(&settings).count(), 1);
        assert_eq!(settings["permissions"]["allow"][0], "Bash(ls)");
        assert_eq!(remove_entries(&mut settings), 0);
    }
}
