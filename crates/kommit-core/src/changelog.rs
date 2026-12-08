//! `CHANGELOG.md` in the Keep a Changelog format. A bot with changelog entries
//! turned on adds one line under `## [Unreleased]` before each user-facing
//! commit, so the entry lands in the same commit as the change it describes.

use std::fs;

use anyhow::{Context, Result, ensure};

use crate::git::Repository;

pub const PATH: &str = "CHANGELOG.md";

/// Keep a Changelog sections, in the order they appear in a release.
pub const SECTIONS: [&str; 6] = [
    "Added",
    "Changed",
    "Deprecated",
    "Removed",
    "Fixed",
    "Security",
];

const ENTRY_LIMIT: usize = 300;

/// The top of a new changelog.
pub fn header() -> &'static str {
    concat!(
        "# Changelog\n\n",
        "All notable changes to this project are documented in this file.\n\n",
        "The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), ",
        "and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).\n\n",
        "## [Unreleased]\n"
    )
}

/// The canonical spelling of a section name, matched case-insensitively.
pub fn section(name: &str) -> Result<&'static str> {
    let name = name.trim();
    SECTIONS
        .into_iter()
        .find(|known| known.eq_ignore_ascii_case(name))
        .with_context(|| {
            format!(
                "Unknown section {name}. Use one of: {}.",
                SECTIONS.join(", ")
            )
        })
}

/// Returns the changelog with `entry` listed under `## [Unreleased]` → `### section`,
/// and whether it was added (false when the same line is already there).
pub fn add_entry(
    existing: Option<&str>,
    section_name: &str,
    entry: &str,
) -> Result<(String, bool)> {
    let section = section(section_name)?;
    let entry = clean_entry(entry)?;
    let source = existing
        .filter(|text| !text.trim().is_empty())
        .unwrap_or(header());
    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut lines: Vec<String> = source
        .trim_end()
        .split('\n')
        .map(|line| line.trim_end_matches('\r').to_owned())
        .collect();

    let unreleased = match lines.iter().position(|line| is_unreleased(line)) {
        Some(index) => index,
        None => {
            // Above the newest release, or at the end when there is none yet.
            let at = lines
                .iter()
                .position(|line| is_release(line))
                .unwrap_or(lines.len());
            insert_block(&mut lines, at, vec!["## [Unreleased]".into()]);
            lines.iter().position(|line| is_unreleased(line)).unwrap()
        }
    };
    let start = unreleased + 1;
    let end = next(&lines, start, is_release);
    let heading = format!("### {section}");
    let bullet = format!("- {entry}");

    match (start..end).find(|&index| lines[index].trim().eq_ignore_ascii_case(&heading)) {
        Some(found) => {
            let sub_end = next(&lines, found + 1, |line| line.starts_with('#'));
            if lines[found + 1..sub_end]
                .iter()
                .any(|line| line.trim().eq_ignore_ascii_case(&bullet))
            {
                return Ok((join(&lines, newline), false));
            }
            let mut at = sub_end;
            while at > found + 1 && lines[at - 1].trim().is_empty() {
                at -= 1;
            }
            lines.insert(at, bullet);
            if lines.get(at + 1).is_some_and(|line| line.starts_with('#')) {
                lines.insert(at + 1, String::new());
            }
        }
        None => {
            let rank = |name: &str| {
                SECTIONS
                    .iter()
                    .position(|known| known.eq_ignore_ascii_case(name.trim()))
                    .unwrap_or(SECTIONS.len())
            };
            let ours = rank(section);
            let at = (start..end)
                .find(|&index| {
                    lines[index]
                        .strip_prefix("### ")
                        .is_some_and(|name| rank(name) > ours)
                })
                .unwrap_or(end);
            insert_block(&mut lines, at, vec![heading, bullet]);
        }
    }
    Ok((join(&lines, newline), true))
}

/// Adds an entry to the repository's changelog and stages the file.
pub fn record(repo: &Repository, section_name: &str, entry: &str) -> Result<String> {
    let path = repo.root().join(PATH);
    ensure!(
        !fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink()),
        "{PATH} is a symbolic link; leaving it alone."
    );
    let existing = match fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error).with_context(|| format!("Could not read {PATH}")),
    };
    let (text, added) = add_entry(existing.as_deref(), section_name, entry)?;
    let section = section(section_name)?;
    if !added {
        return Ok(format!(
            "{PATH} already lists this entry under {section}. Nothing changed."
        ));
    }
    fs::write(&path, text).with_context(|| format!("Could not write {PATH}"))?;
    let staged = repo.stage(&[PATH.to_owned()], false)?;
    Ok(format!(
        "Added to {PATH} under [Unreleased] → {section}.\n{staged}"
    ))
}

fn clean_entry(entry: &str) -> Result<String> {
    let entry = entry.split_whitespace().collect::<Vec<_>>().join(" ");
    let entry = entry.trim_start_matches(['-', '*', '+']).trim().to_owned();
    ensure!(
        !entry.is_empty(),
        "Write a short entry describing the change."
    );
    ensure!(
        entry.chars().count() <= ENTRY_LIMIT,
        "Keep the entry under {ENTRY_LIMIT} characters."
    );
    ensure!(
        !entry.starts_with('#'),
        "Write the entry as plain text, not a heading."
    );
    Ok(entry)
}

fn is_release(line: &str) -> bool {
    line.starts_with("## ")
}

fn is_unreleased(line: &str) -> bool {
    let heading = line.trim().to_ascii_lowercase();
    heading.starts_with("## [unreleased]") || heading == "## unreleased"
}

/// The first index at or after `from` whose line matches, or the end.
fn next(lines: &[String], from: usize, matches: impl Fn(&str) -> bool) -> usize {
    (from..lines.len())
        .find(|&index| matches(&lines[index]))
        .unwrap_or(lines.len())
}

/// Inserts lines at `at`, adding blank lines so the block is set apart from
/// its neighbours.
fn insert_block(lines: &mut Vec<String>, at: usize, block: Vec<String>) {
    let blank = |index: usize| lines[index].trim().is_empty();
    let mut insert = Vec::with_capacity(block.len() + 2);
    if at > 0 && !blank(at - 1) {
        insert.push(String::new());
    }
    insert.extend(block);
    if at < lines.len() && !blank(at) {
        insert.push(String::new());
    }
    lines.splice(at..at, insert);
}

fn join(lines: &[String], newline: &str) -> String {
    let mut text = lines.join(newline);
    text.push_str(newline);
    text
}

#[cfg(test)]
mod tests {
    use super::{add_entry, header, record};
    use crate::git::Repository;
    use crate::testing::TempRepo;

    #[test]
    fn starts_a_changelog_when_there_is_none() {
        let (text, added) = add_entry(None, "added", "Export to CSV.").unwrap();
        assert!(added);
        assert!(text.starts_with(header().trim_end()));
        assert!(text.ends_with("## [Unreleased]\n\n### Added\n- Export to CSV.\n"));
    }

    #[test]
    fn keeps_sections_in_order_and_above_releases() {
        let existing = "# Changelog\n\n## [Unreleased]\n\n### Fixed\n- Crash on start.\n\n## [1.0.0] - 2026-01-01\n\n### Added\n- First release.\n";
        let (text, _) = add_entry(Some(existing), "Added", "Dark mode.").unwrap();
        let (text, _) = add_entry(Some(&text), "fixed", "Wrong totals.").unwrap();
        let (text, _) = add_entry(Some(&text), "Security", "Escape titles.").unwrap();
        assert_eq!(
            text,
            "# Changelog\n\n## [Unreleased]\n\n### Added\n- Dark mode.\n\n### Fixed\n- Crash on start.\n- Wrong totals.\n\n### Security\n- Escape titles.\n\n## [1.0.0] - 2026-01-01\n\n### Added\n- First release.\n"
        );
    }

    #[test]
    fn adds_unreleased_above_the_newest_release_and_skips_duplicates() {
        let existing = "# Changelog\r\n\r\n## [0.1.0]\r\n- Old.\r\n";
        let (text, added) = add_entry(Some(existing), "Changed", "- Faster   sync").unwrap();
        assert!(added);
        assert_eq!(
            text,
            "# Changelog\r\n\r\n## [Unreleased]\r\n\r\n### Changed\r\n- Faster sync\r\n\r\n## [0.1.0]\r\n- Old.\r\n"
        );
        let (again, added) = add_entry(Some(&text), "changed", "Faster sync").unwrap();
        assert!(!added);
        assert_eq!(again, text);
    }

    #[test]
    fn rejects_unknown_sections_and_empty_entries() {
        assert!(add_entry(None, "Misc", "Thing").is_err());
        assert!(add_entry(None, "Added", "  - ").is_err());
        assert!(add_entry(None, "Added", "## Heading").is_err());
    }

    #[test]
    fn records_and_stages_the_entry() {
        let fixture = TempRepo::new();
        let repo = Repository::discover(fixture.root()).unwrap();
        let output = record(&repo, "Fixed", "Handle empty input.").unwrap();
        assert!(output.contains("CHANGELOG.md"), "{output}");
        let staged = fixture.git(&["diff", "--cached", "--name-only"]);
        assert_eq!(staged.trim(), "CHANGELOG.md");
        let text = std::fs::read_to_string(fixture.path.join("CHANGELOG.md")).unwrap();
        assert!(text.contains("### Fixed\n- Handle empty input.\n"));
    }
}
