use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const REFRESH: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub head: String,
    pub dirty: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Watcher {
    states: Arc<Mutex<HashMap<PathBuf, Status>>>,
}

impl Watcher {
    pub fn watch(paths: Vec<PathBuf>) -> Self {
        let watcher = Self::default();
        let states = Arc::clone(&watcher.states);

        let started = thread::Builder::new()
            .name("muxlo-git".to_string())
            .spawn(move || poll(&paths, &states));

        if started.is_err() {
            return Self::default();
        }

        watcher
    }

    pub fn status(&self, path: &Path) -> Option<Status> {
        self.states.lock().ok()?.get(path).cloned()
    }
}

fn poll(paths: &[PathBuf], states: &Mutex<HashMap<PathBuf, Status>>) {
    loop {
        for path in paths {
            let found = read(path);

            let Ok(mut states) = states.lock() else {
                return;
            };

            match found {
                Some(status) => states.insert(path.clone(), status),
                None => states.remove(path),
            };
        }

        thread::sleep(REFRESH);
    }
}

fn read(path: &Path) -> Option<Status> {
    let output = Command::new("git")
        .arg("--no-optional-locks")
        .args(["status", "--porcelain=v2", "--branch"])
        .current_dir(path)
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    parse(&String::from_utf8_lossy(&output.stdout))
}

fn parse(output: &str) -> Option<Status> {
    let mut head = None;
    let mut oid = None;
    let mut dirty = false;

    for line in output.lines() {
        match line.strip_prefix("# ") {
            Some(header) => match header.split_once(' ') {
                Some(("branch.head", name)) => head = Some(name.to_string()),
                Some(("branch.oid", sha)) => oid = Some(sha.to_string()),
                _ => {}
            },
            None => dirty |= !line.is_empty(),
        }
    }

    let head = match head?.as_str() {
        "(detached)" => detached(oid.as_deref()),
        name => name.to_string(),
    };

    Some(Status { head, dirty })
}

fn detached(oid: Option<&str>) -> String {
    match oid {
        Some(sha) if sha.len() >= 7 => sha[..7].to_string(),
        _ => "detached".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clean_branch_reads_as_clean() {
        let status = parse(
            "# branch.oid 1a2b3c4d5e6f\n\
             # branch.head main\n\
             # branch.upstream origin/main\n\
             # branch.ab +0 -0\n",
        )
        .expect("a branch line means a repository");

        assert_eq!(status.head, "main");
        assert!(!status.dirty);
    }

    #[test]
    fn any_entry_at_all_means_dirty() {
        let changed = parse(
            "# branch.head main\n\
             1 .M N... 100644 100644 100644 aaa bbb src/app.rs\n",
        )
        .expect("a branch line means a repository");

        let untracked =
            parse("# branch.head main\n? notes.md\n").expect("a branch line means a repository");

        assert!(changed.dirty);
        assert!(untracked.dirty);
    }

    #[test]
    fn a_detached_head_shows_the_commit() {
        let status = parse("# branch.oid 1a2b3c4d5e6f7a8b\n# branch.head (detached)\n")
            .expect("a branch line means a repository");

        assert_eq!(status.head, "1a2b3c4");
    }

    #[test]
    fn output_without_a_branch_line_is_not_a_repository() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("? stray.txt\n"), None);
    }

    #[test]
    fn muxlos_own_checkout_reads_back() {
        let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

        let status = read(&here).expect("muxlo is developed in a git repository");

        assert!(!status.head.is_empty());
    }
}
