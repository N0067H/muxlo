use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};

const REFRESH: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub head: String,
    pub dirty: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    pub head: String,
}

#[derive(Debug, Clone, Default)]
pub struct Watcher {
    paths: Arc<Mutex<Vec<PathBuf>>>,
    states: Arc<Mutex<HashMap<PathBuf, Status>>>,
}

impl Watcher {
    pub fn watch(paths: Vec<PathBuf>) -> Self {
        let watcher = Self {
            paths: Arc::new(Mutex::new(paths)),
            states: Arc::default(),
        };

        let watched = Arc::clone(&watcher.paths);
        let states = Arc::clone(&watcher.states);

        let started = thread::Builder::new()
            .name("muxlo-git".to_string())
            .spawn(move || poll(&watched, &states));

        if started.is_err() {
            return Self::default();
        }

        watcher
    }

    pub fn add(&self, path: PathBuf) {
        if let Ok(mut paths) = self.paths.lock()
            && !paths.contains(&path)
        {
            paths.push(path);
        }
    }

    pub fn status(&self, path: &Path) -> Option<Status> {
        self.states.lock().ok()?.get(path).cloned()
    }
}

pub fn worktrees(repo: &Path) -> Result<Vec<Worktree>> {
    let listed = run(repo, &["worktree", "list", "--porcelain"])?;

    Ok(listing(&listed))
}

pub fn add_worktree(repo: &Path, path: &Path, branch: &str) -> Result<()> {
    let known = run(repo, &["rev-parse", "--verify", "--quiet", &heads(branch)]).is_ok();
    let path = path.to_string_lossy().to_string();

    let arguments = match known {
        true => vec!["worktree", "add", &path, branch],
        false => vec!["worktree", "add", "-b", branch, &path],
    };

    run(repo, &arguments)?;

    Ok(())
}

pub fn remove_worktree(repo: &Path, path: &Path) -> Result<()> {
    run(repo, &["worktree", "remove", &path.to_string_lossy()])?;

    Ok(())
}

fn run(repo: &Path, arguments: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .arg("--no-optional-locks")
        .args(arguments)
        .current_dir(repo)
        .output()
        .with_context(|| format!("could not run git in {}", repo.display()))?;

    if !output.status.success() {
        let complaint = String::from_utf8_lossy(&output.stderr);

        bail!("{}", complaint.trim());
    }

    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn heads(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

fn listing(output: &str) -> Vec<Worktree> {
    let mut worktrees = Vec::new();
    let mut path = None;

    for line in output.lines() {
        match line.split_once(' ') {
            Some(("worktree", found)) => path = Some(PathBuf::from(found)),
            Some(("branch", reference)) => {
                let head = reference.strip_prefix("refs/heads/").unwrap_or(reference);

                if let Some(path) = path.take() {
                    worktrees.push(Worktree {
                        path,
                        head: head.to_string(),
                    });
                }
            }
            _ if line == "detached" => {
                if let Some(path) = path.take() {
                    worktrees.push(Worktree {
                        path,
                        head: "detached".to_string(),
                    });
                }
            }
            _ => {}
        }
    }

    worktrees
}

fn poll(paths: &Mutex<Vec<PathBuf>>, states: &Mutex<HashMap<PathBuf, Status>>) {
    loop {
        let Ok(watched) = paths.lock().map(|paths| paths.clone()) else {
            return;
        };

        for path in watched {
            let found = read(&path);

            let Ok(mut states) = states.lock() else {
                return;
            };

            match found {
                Some(status) => states.insert(path.clone(), status),
                None => states.remove(&path),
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
    fn a_worktree_listing_pairs_each_path_with_its_head() {
        let listed = listing(
            "worktree /home/a/muxlo\n\
             HEAD 1a2b3c4\n\
             branch refs/heads/main\n\
             \n\
             worktree /home/a/muxlo-fix\n\
             HEAD 5d6e7f8\n\
             branch refs/heads/fix/resize\n\
             \n\
             worktree /home/a/muxlo-look\n\
             HEAD 9a0b1c2\n\
             detached\n",
        );

        assert_eq!(
            listed,
            vec![
                Worktree {
                    path: PathBuf::from("/home/a/muxlo"),
                    head: "main".to_string(),
                },
                Worktree {
                    path: PathBuf::from("/home/a/muxlo-fix"),
                    head: "fix/resize".to_string(),
                },
                Worktree {
                    path: PathBuf::from("/home/a/muxlo-look"),
                    head: "detached".to_string(),
                },
            ]
        );
    }

    #[test]
    fn muxlo_lists_its_own_worktree() {
        let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

        let listed = worktrees(&here).expect("muxlo is developed in a git repository");

        assert!(!listed.is_empty());
    }

    #[test]
    fn git_complaints_come_back_as_errors() {
        let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

        let failed = run(&here, &["worktree", "remove", "/nowhere/at/all"])
            .expect_err("removing a worktree that is not there should fail");

        assert!(!format!("{failed}").is_empty());
    }

    #[test]
    fn muxlos_own_checkout_reads_back() {
        let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

        let status = read(&here).expect("muxlo is developed in a git repository");

        assert!(!status.head.is_empty());
    }
}
