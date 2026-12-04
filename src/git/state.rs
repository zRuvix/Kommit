use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::Serialize;

use super::{DISPLAY_LIMIT, Repository, run};

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Operation {
    Merge,
    CherryPick,
    Revert,
    Rebase,
    Am,
    Sequencer,
    Bisect,
}

#[derive(Default, Serialize)]
struct State<'a> {
    branch: Option<&'a str>,
    head: Option<&'a str>,
    unborn: bool,
    detached: bool,
    upstream: Option<&'a str>,
    ahead: Option<u64>,
    behind: Option<u64>,
    operations: Vec<Operation>,
    changes: Vec<Change<'a>>,
    truncated: bool,
}

#[derive(Serialize)]
struct Change<'a> {
    path: &'a str,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    index: Option<char>,
    #[serde(skip_serializing_if = "Option::is_none")]
    worktree: Option<char>,
    #[serde(skip_serializing_if = "Option::is_none")]
    conflict: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    original_path: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    submodule: Option<&'a str>,
}

impl Repository {
    pub fn state(&self, limit: usize) -> Result<String> {
        let status = run(
            &self.root,
            &[
                "status",
                "--porcelain=v2",
                "--branch",
                "--ahead-behind",
                "--untracked-files=all",
                "-z",
            ],
            limit,
        )?;
        State::parse(&status, self.operations()?, limit)
    }

    pub(super) fn operations(&self) -> Result<Vec<Operation>> {
        let markers = [
            ("MERGE_HEAD", Operation::Merge),
            ("CHERRY_PICK_HEAD", Operation::CherryPick),
            ("REVERT_HEAD", Operation::Revert),
            ("rebase-apply", Operation::Rebase),
            ("rebase-merge", Operation::Rebase),
            ("sequencer", Operation::Sequencer),
            ("BISECT_START", Operation::Bisect),
        ];
        let mut args = vec!["rev-parse", "--path-format=absolute"];
        for (marker, _) in markers {
            args.extend(["--git-path", marker]);
        }
        let paths = run(&self.root, &args, DISPLAY_LIMIT)?;
        ensure!(
            paths.lines().count() == markers.len(),
            "Git returned unexpected operation paths."
        );
        let mut operations = Vec::new();
        for ((_, mut operation), path) in markers.into_iter().zip(paths.lines()) {
            let path = Path::new(path);
            if !path.exists() {
                continue;
            }
            if operation == Operation::Rebase && path.join("applying").exists() {
                operation = Operation::Am;
            }
            if !operations.contains(&operation) {
                operations.push(operation);
            }
        }
        Ok(operations)
    }
}

impl<'a> State<'a> {
    fn parse(raw: &'a str, operations: Vec<Operation>, limit: usize) -> Result<String> {
        // The command reader may cut off the last record and append a truncation notice.
        let (complete, tail) = raw.rsplit_once('\0').unwrap_or(("", raw));
        let mut records = complete.split_terminator('\0').peekable();
        let mut state = Self {
            operations,
            truncated: !tail.is_empty(),
            ..Self::default()
        };
        while let Some(header) = records.next_if(|record| record.starts_with("# ")) {
            state.read_header(header);
        }
        ensure!(
            (state.head.is_some() || state.unborn) && (state.branch.is_some() || state.detached),
            "Git returned incomplete branch information."
        );

        // Budget the JSON as well as the raw Git output. Keep whole change records.
        let mut remaining = limit.saturating_sub(serde_json::to_vec(&state)?.len());
        while let Some(record) = records.next() {
            let change = if let Some(path) = record.strip_prefix("? ") {
                Change {
                    path,
                    kind: "untracked",
                    index: None,
                    worktree: None,
                    conflict: None,
                    original_path: None,
                    submodule: None,
                }
            } else {
                let (fields, kind) = match record.as_bytes().first() {
                    Some(b'1') => (9, "tracked"),
                    Some(b'2') => (10, "rename_or_copy"),
                    Some(b'u') => (11, "conflict"),
                    _ => continue,
                };
                let mut parts = record.splitn(fields, ' ');
                let codes = parts.nth(1).context("Missing Git change status.")?;
                let submodule = parts.next().filter(|code| code.starts_with('S'));
                let path = parts.last().context("Missing Git change path.")?;
                let original_path = if fields == 10 { records.next() } else { None };
                if fields == 10 && original_path.is_none() {
                    state.truncated = true;
                    break;
                }
                let conflict = (kind == "conflict").then_some(codes);
                let mut changes = if conflict.is_some() { "" } else { codes }.chars();
                Change {
                    path,
                    kind,
                    index: changes.next().filter(|&code| code != '.'),
                    worktree: changes.next().filter(|&code| code != '.'),
                    conflict,
                    original_path,
                    submodule,
                }
            };
            let size = serde_json::to_vec(&change)?.len() + 1;
            if size > remaining {
                state.truncated = true;
                break;
            }
            remaining -= size;
            state.changes.push(change);
        }
        Ok(serde_json::to_string(&state)?)
    }

    fn read_header(&mut self, header: &'a str) {
        if let Some(head) = header.strip_prefix("# branch.oid ") {
            self.unborn = head == "(initial)";
            self.head = (!self.unborn).then_some(head);
        } else if let Some(branch) = header.strip_prefix("# branch.head ") {
            self.detached = branch == "(detached)";
            self.branch = (!self.detached).then_some(branch);
        } else if let Some(upstream) = header.strip_prefix("# branch.upstream ") {
            self.upstream = Some(upstream);
        } else if let Some((ahead, behind)) = header
            .strip_prefix("# branch.ab +")
            .and_then(|counts| counts.split_once(" -"))
        {
            self.ahead = ahead.parse().ok();
            self.behind = behind.parse().ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{Operation, State};

    #[test]
    fn reads_branch_tracking_and_both_versions_of_a_path() {
        let raw = concat!(
            "# branch.oid 1234567\0# branch.head topic\0",
            "# branch.upstream origin/topic\0# branch.ab +3 -2\0",
            "1 MM N... 100644 100644 100644 ab cd path with spaces.txt\0",
            "2 R. N... 100644 100644 100644 ab cd R100 new.txt\0old.txt\0",
            "u UU N... 100644 100644 100644 100644 ab cd ef conflict.txt\0",
            "? dir/new\nfile.txt\0",
        );
        let result = State::parse(raw, vec![Operation::Merge], 4096).unwrap();
        let state: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(state["branch"], "topic");
        assert_eq!(state["upstream"], "origin/topic");
        assert_eq!(state["ahead"], 3);
        assert_eq!(state["behind"], 2);
        assert_eq!(state["operations"], json!(["merge"]));
        assert_eq!(
            state["changes"][0],
            json!({"path":"path with spaces.txt","kind":"tracked","index":"M","worktree":"M"})
        );
        assert_eq!(state["changes"][1]["original_path"], "old.txt");
        assert_eq!(
            state["changes"][2],
            json!({"path":"conflict.txt","kind":"conflict","conflict":"UU"})
        );
        assert_eq!(state["changes"][3]["path"], "dir/new\nfile.txt");
        assert_eq!(state["truncated"], false);
    }

    #[test]
    fn keeps_unborn_branch_and_marks_partial_records() {
        let raw = concat!(
            "# branch.oid (initial)\0# branch.head main\0? good.txt\0",
            "2 R. N... 100644 100644 100644 ab cd R100 moved.txt\0",
            "partial\n[Git output truncated.]\n",
        );
        let result = State::parse(raw, vec![], 4096).unwrap();
        let state: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(state["branch"], "main");
        assert_eq!(state["unborn"], true);
        assert!(state["head"].is_null());
        assert_eq!(
            state["changes"],
            json!([{"path":"good.txt","kind":"untracked"}])
        );
        assert_eq!(state["truncated"], true);
    }

    #[test]
    fn caps_serialized_paths_and_keeps_detached_head() {
        let raw = format!(
            "# branch.oid abc1234\0# branch.head (detached)\0? small.txt\0? {}\0",
            "\n".repeat(400)
        );
        let result = State::parse(&raw, vec![], 260).unwrap();
        assert!(result.len() <= 260);
        let state: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(state["head"], "abc1234");
        assert_eq!(state["detached"], true);
        assert!(state["branch"].is_null());
        assert_eq!(
            state["changes"],
            json!([{"path":"small.txt","kind":"untracked"}])
        );
        assert_eq!(state["truncated"], true);
    }
}
