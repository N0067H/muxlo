use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use crate::project;

const COMMANDS: &[&str] = &["open", "add", "project", "new", "close", "quit"];

pub fn resolve(word: &str) -> Result<&'static str> {
    if let Some(exact) = COMMANDS.iter().find(|command| **command == word) {
        return Ok(exact);
    }

    let found: Vec<&&str> = COMMANDS
        .iter()
        .filter(|command| command.starts_with(word))
        .collect();

    match found.as_slice() {
        [only] => Ok(only),
        [] => bail!("{word} is not a command"),
        several => bail!(
            "{word} is any of: {}",
            several
                .iter()
                .map(|command| command.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

#[derive(Debug, Clone, Default)]
pub struct Prompt {
    text: String,
    history: Vec<String>,
    draft: Option<String>,
    recalled: Option<usize>,
    completion: Option<Completion>,
}

#[derive(Debug, Clone)]
struct Completion {
    produced: String,
    start: usize,
    candidates: Vec<String>,
    chosen: Option<usize>,
}

impl Prompt {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn candidates(&self) -> &[String] {
        match &self.completion {
            Some(completion) if completion.produced == self.text => &completion.candidates,
            _ => &[],
        }
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.draft = None;
        self.recalled = None;
        self.completion = None;
    }

    pub fn push(&mut self, character: char) {
        self.text.push(character);
        self.completion = None;
    }

    pub fn pop(&mut self) {
        self.text.pop();
        self.completion = None;
    }

    pub fn submit(&mut self) -> String {
        let line = self.text.clone();

        if !line.trim().is_empty() && self.history.last() != Some(&line) {
            self.history.push(line.clone());
        }

        self.clear();

        line
    }

    pub fn recall(&mut self, step: isize) {
        if self.history.is_empty() {
            return;
        }

        self.completion = None;

        let last = self.history.len() - 1;

        let next = match (self.recalled, step < 0) {
            (None, true) => Some(last),
            (None, false) => None,
            (Some(0), true) => Some(0),
            (Some(index), true) => Some(index - 1),
            (Some(index), false) if index < last => Some(index + 1),
            (Some(_), false) => None,
        };

        if self.recalled.is_none() && next.is_some() {
            self.draft = Some(self.text.clone());
        }

        self.text = match next {
            Some(index) => self.history[index].clone(),
            None => self.draft.take().unwrap_or_default(),
        };

        self.recalled = next;
    }

    pub fn complete(&mut self, projects: &[String]) {
        let stale = match &self.completion {
            Some(completion) => completion.produced != self.text,
            None => true,
        };

        if stale {
            let (start, candidates) = candidates(&self.text, projects);

            self.completion = Some(Completion {
                produced: self.text.clone(),
                start,
                candidates,
                chosen: None,
            });
        }

        let Some(completion) = self.completion.as_mut() else {
            return;
        };

        if completion.candidates.is_empty() {
            return;
        }

        let word = &completion.produced[completion.start..];
        let shared = shared_prefix(&completion.candidates);

        let mut replacement = match completion.chosen {
            None if shared.len() > word.len() => shared,
            None => {
                completion.chosen = Some(0);
                completion.candidates[0].clone()
            }
            Some(index) => {
                let next = (index + 1) % completion.candidates.len();
                completion.chosen = Some(next);
                completion.candidates[next].clone()
            }
        };

        let settled = completion.candidates.len() == 1;

        if settled && !replacement.ends_with('/') {
            replacement.push(' ');
        }

        self.text = format!("{}{replacement}", &completion.produced[..completion.start]);

        if settled {
            self.completion = None;
            return;
        }

        completion.produced = self.text.clone();
        completion.start = self.text.len() - replacement.len();
    }
}

fn candidates(text: &str, projects: &[String]) -> (usize, Vec<String>) {
    let start = text
        .rfind(char::is_whitespace)
        .map_or(0, |index| index + character_width(text, index));
    let word = &text[start..];
    let command = text[..start].split_whitespace().next().map(resolve);

    let found = match command {
        None => matching(COMMANDS.iter().map(|command| command.to_string()), word),
        Some(Ok("open")) => directories(word),
        Some(Ok("project")) => matching(projects.iter().cloned(), word),
        Some(Ok("new")) => matching(programs(), word),
        Some(_) => Vec::new(),
    };

    (start, found)
}

fn directories(word: &str) -> Vec<String> {
    let (prefix, stem) = match word.rfind('/') {
        Some(index) => word.split_at(index + 1),
        None => ("", word),
    };

    let directory = match prefix {
        "" => PathBuf::from("."),
        _ => project::expand(Path::new(prefix)),
    };

    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };

    let mut found: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with(stem) && (stem.starts_with('.') || !name.starts_with('.')))
        .map(|name| format!("{prefix}{name}/"))
        .collect();

    found.sort();

    found
}

fn programs() -> impl Iterator<Item = String> {
    let paths = env::var_os("PATH").map(|path| env::split_paths(&path).collect::<Vec<_>>());

    paths
        .unwrap_or_default()
        .into_iter()
        .filter_map(|directory| fs::read_dir(directory).ok())
        .flat_map(|entries| entries.flatten())
        .filter(|entry| !entry.path().is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect::<BTreeSet<_>>()
        .into_iter()
}

fn matching(names: impl Iterator<Item = String>, word: &str) -> Vec<String> {
    names.filter(|name| name.starts_with(word)).collect()
}

fn shared_prefix(candidates: &[String]) -> String {
    let Some(first) = candidates.first() else {
        return String::new();
    };

    let length = first
        .char_indices()
        .take_while(|(index, character)| {
            let end = index + character.len_utf8();

            candidates
                .iter()
                .all(|candidate| candidate.get(..end) == first.get(..end))
        })
        .map(|(index, character)| index + character.len_utf8())
        .last()
        .unwrap_or(0);

    first[..length].to_string()
}

fn character_width(text: &str, index: usize) -> usize {
    text[index..].chars().next().map_or(1, char::len_utf8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrows_walk_back_through_what_was_run_and_return_the_draft() {
        let mut prompt = Prompt::default();

        run(&mut prompt, "new zsh");
        run(&mut prompt, "project muxlo");
        type_in(&mut prompt, "clo");

        prompt.recall(-1);
        assert_eq!(prompt.text(), "project muxlo");

        prompt.recall(-1);
        assert_eq!(prompt.text(), "new zsh");

        prompt.recall(-1);
        assert_eq!(prompt.text(), "new zsh");

        prompt.recall(1);
        assert_eq!(prompt.text(), "project muxlo");

        prompt.recall(1);
        assert_eq!(prompt.text(), "clo");
    }

    #[test]
    fn a_line_run_twice_in_a_row_is_remembered_once() {
        let mut prompt = Prompt::default();

        run(&mut prompt, "close");
        run(&mut prompt, "close");
        run(&mut prompt, "   ");

        assert_eq!(prompt.history, vec!["close".to_string()]);
    }

    #[test]
    fn tab_fills_in_as_far_as_every_candidate_agrees() {
        let mut prompt = Prompt::default();
        type_in(&mut prompt, "pro");

        prompt.complete(&[]);

        assert_eq!(prompt.text(), "project ");
    }

    #[test]
    fn tab_cycles_once_there_is_nothing_left_to_share() {
        let mut prompt = Prompt::default();
        type_in(&mut prompt, "project ");
        let projects = ["muxlo".to_string(), "notes".to_string()];

        prompt.complete(&projects);
        assert_eq!(prompt.text(), "project muxlo");

        prompt.complete(&projects);
        assert_eq!(prompt.text(), "project notes");

        prompt.complete(&projects);
        assert_eq!(prompt.text(), "project muxlo");
    }

    #[test]
    fn tab_on_a_word_nothing_matches_leaves_the_line_alone() {
        let mut prompt = Prompt::default();
        type_in(&mut prompt, "project zz");

        prompt.complete(&["muxlo".to_string()]);

        assert_eq!(prompt.text(), "project zz");
        assert!(prompt.candidates().is_empty());
    }

    #[test]
    fn a_shortened_command_completes_its_argument_like_the_long_one() {
        let projects = ["web".to_string(), "api".to_string()];

        let (_, long) = candidates("project ", &projects);
        let (_, short) = candidates("p ", &projects);

        assert_eq!(short, long);
        assert_eq!(short, projects);
    }

    #[test]
    fn a_command_without_completions_offers_none() {
        let (_, found) = candidates("close ", &["muxlo".to_string()]);

        assert!(found.is_empty());
    }

    #[test]
    fn directories_complete_under_the_prefix_that_was_typed() {
        let here = env!("CARGO_MANIFEST_DIR");

        let found = directories(&format!("{here}/src/ap"));

        assert_eq!(found, vec![format!("{here}/src/app/")]);
    }

    #[test]
    fn directory_completion_skips_files_and_hidden_entries() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("the workspace root is two levels up");

        let found = directories(&format!("{}/", root.display()));

        assert!(found.iter().any(|name| name.ends_with("/crates/")));
        assert!(!found.iter().any(|name| name.ends_with("Cargo.toml")));
        assert!(!found.iter().any(|name| name.contains("/.git")));
    }

    #[test]
    fn a_command_can_be_shortened_as_long_as_it_stays_unambiguous() {
        assert_eq!(resolve("o").ok(), Some("open"));
        assert_eq!(resolve("pro").ok(), Some("project"));
        assert_eq!(resolve("q").ok(), Some("quit"));
        assert_eq!(resolve("close").ok(), Some("close"));
    }

    #[test]
    fn a_word_that_is_not_a_command_says_so() {
        let refused = resolve("teleport").expect_err("teleport is not a command");

        assert_eq!(format!("{refused}"), "teleport is not a command");
    }

    #[test]
    fn the_shared_prefix_stops_where_the_candidates_part() {
        let candidates = ["muxlo".to_string(), "muxlod".to_string()];

        assert_eq!(shared_prefix(&candidates), "muxlo");
        assert_eq!(shared_prefix(&[]), "");
    }

    fn type_in(prompt: &mut Prompt, line: &str) {
        for character in line.chars() {
            prompt.push(character);
        }
    }

    fn run(prompt: &mut Prompt, line: &str) {
        type_in(prompt, line);
        prompt.submit();
    }
}
