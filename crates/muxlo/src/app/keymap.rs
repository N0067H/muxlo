use std::collections::HashMap;
use std::fmt::{self, Display};
use std::str::FromStr;

use anyhow::{Result, anyhow, bail};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::Deserialize;

use crate::app::Prefix;
use crate::config;

const FILE: &str = "keys.toml";
const UNBIND: &str = "none";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    ToggleMode,
    Insert,
    Command,
    Palette,
    Prefix(Prefix),
    NextTab,
    PreviousTab,
    FirstTab,
    LastTab,
    LastUsedTab,
    SelectTab(usize),
    NextProject,
    PreviousProject,
    FirstProject,
    LastProject,
    NewTab,
    CloseTab,
    NextWaiting,
    PreviousWaiting,
    ToggleChrome,
    ScrollUp,
    ScrollDown,
    ScrollBottom,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Global,
    Normal,
    Goto,
    Space,
    Next,
    Previous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    code: KeyCode,
    modifiers: KeyModifiers,
}

#[derive(Debug, Clone)]
pub struct Keymap {
    bindings: HashMap<(Section, Key), Action>,
}

impl Keymap {
    pub fn load() -> Result<Self> {
        let mut keymap = Self::default();
        let overrides: Overrides = config::read(FILE)?;

        for (section, keys) in overrides.0 {
            let section = section.parse()?;

            for (key, action) in keys {
                let key = (section, key.parse()?);

                if action == UNBIND {
                    keymap.bindings.remove(&key);

                    continue;
                }

                keymap.bindings.insert(key, action.parse()?);
            }
        }

        Ok(keymap)
    }

    pub fn action(&self, section: Section, key: KeyEvent) -> Option<Action> {
        self.bindings.get(&(section, Key::from(key))).copied()
    }

    pub fn palette(&self) -> Vec<Choice> {
        ORDER
            .iter()
            .filter(|action| !matches!(action, Action::Palette))
            .filter_map(|action| {
                let (section, key) = self.anywhere(*action)?;

                Some(Choice {
                    action: *action,
                    label: action.label(),
                    keys: self.sequence(section, key),
                })
            })
            .collect()
    }

    fn anywhere(&self, action: Action) -> Option<(Section, Key)> {
        [
            Section::Normal,
            Section::Goto,
            Section::Space,
            Section::Next,
            Section::Previous,
            Section::Global,
        ]
        .into_iter()
        .find_map(|section| Some((section, self.key(section, action)?)))
    }

    fn sequence(&self, section: Section, key: Key) -> String {
        let opener = match section {
            Section::Normal | Section::Global => None,
            Section::Goto => self.key(Section::Normal, Action::Prefix(Prefix::Goto)),
            Section::Space => self.key(Section::Normal, Action::Prefix(Prefix::Space)),
            Section::Next => self.key(Section::Normal, Action::Prefix(Prefix::Next)),
            Section::Previous => self.key(Section::Normal, Action::Prefix(Prefix::Previous)),
        };

        match opener {
            Some(opener) => format!("{opener} {key}"),
            None => format!("{key}"),
        }
    }

    pub fn hint(&self, section: Section) -> String {
        let entries: Vec<Entry> = match section {
            Section::Normal => SUMMARY.to_vec(),
            _ => ORDER
                .iter()
                .map(|action| Entry::One(*action, action.label()))
                .collect(),
        };

        entries
            .into_iter()
            .filter_map(|entry| self.describe(section, entry))
            .collect::<Vec<_>>()
            .join("  ")
    }

    fn describe(&self, section: Section, entry: Entry) -> Option<String> {
        match entry {
            Entry::One(action, label) => {
                let key = self.key(section, action)?;

                Some(format!("{key} {label}"))
            }
            Entry::Pair(left, right, label) => {
                let left = self.key(section, left)?;
                let right = self.key(section, right)?;

                Some(format!("{left}/{right} {label}"))
            }
        }
    }

    fn key(&self, section: Section, action: Action) -> Option<Key> {
        self.bindings
            .iter()
            .filter(|((bound, _), found)| *bound == section && **found == action)
            .map(|((_, key), _)| *key)
            .min_by_key(|key| {
                let name = format!("{key}");

                (name.chars().count(), name)
            })
    }
}

impl Default for Keymap {
    fn default() -> Self {
        let mut bindings = HashMap::new();

        for (section, key, action) in DEFAULTS {
            let key = key
                .parse()
                .unwrap_or_else(|_| unreachable!("{key} is a default binding"));

            bindings.insert((*section, key), *action);
        }

        for digit in 1..=9usize {
            let key = Key {
                code: KeyCode::Char(char::from_digit(digit as u32, 10).unwrap_or('1')),
                modifiers: KeyModifiers::NONE,
            };

            bindings.insert((Section::Normal, key), Action::SelectTab(digit - 1));
        }

        Self { bindings }
    }
}

impl From<Prefix> for Section {
    fn from(prefix: Prefix) -> Self {
        match prefix {
            Prefix::Goto => Section::Goto,
            Prefix::Space => Section::Space,
            Prefix::Next => Section::Next,
            Prefix::Previous => Section::Previous,
        }
    }
}

impl From<KeyEvent> for Key {
    fn from(key: KeyEvent) -> Self {
        let mut modifiers = key.modifiers;

        if matches!(key.code, KeyCode::Char(_)) {
            modifiers.remove(KeyModifiers::SHIFT);
        }

        Self {
            code: key.code,
            modifiers,
        }
    }
}

impl FromStr for Key {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        let mut modifiers = KeyModifiers::NONE;
        let mut rest = text;

        while let Some((prefix, tail)) = rest.split_once('+') {
            match prefix {
                "ctrl" => modifiers |= KeyModifiers::CONTROL,
                "alt" => modifiers |= KeyModifiers::ALT,
                "shift" => modifiers |= KeyModifiers::SHIFT,
                other => bail!("{other} is not a modifier"),
            }

            rest = tail;
        }

        let code = named(rest)
            .or_else(|| single(rest))
            .ok_or_else(|| anyhow!("{text} is not a key"))?;

        if matches!(code, KeyCode::Char(_)) {
            modifiers.remove(KeyModifiers::SHIFT);
        }

        Ok(Self { code, modifiers })
    }
}

impl FromStr for Section {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        match text {
            "global" => Ok(Section::Global),
            "normal" => Ok(Section::Normal),
            "goto" => Ok(Section::Goto),
            "space" => Ok(Section::Space),
            "next" => Ok(Section::Next),
            "previous" => Ok(Section::Previous),
            other => bail!("{other} is not a key section"),
        }
    }
}

impl FromStr for Action {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        if let Some(number) = text.strip_prefix("select-tab-") {
            let index: usize = number
                .parse()
                .map_err(|_| anyhow!("select-tab- wants a number, not {number}"))?;

            return index
                .checked_sub(1)
                .map(Action::SelectTab)
                .ok_or_else(|| anyhow!("tabs are numbered from one"));
        }

        match text {
            "toggle-mode" => Ok(Action::ToggleMode),
            "insert" => Ok(Action::Insert),
            "command" => Ok(Action::Command),
            "palette" => Ok(Action::Palette),
            "goto" => Ok(Action::Prefix(Prefix::Goto)),
            "space" => Ok(Action::Prefix(Prefix::Space)),
            "next" => Ok(Action::Prefix(Prefix::Next)),
            "previous" => Ok(Action::Prefix(Prefix::Previous)),
            "next-tab" => Ok(Action::NextTab),
            "previous-tab" => Ok(Action::PreviousTab),
            "first-tab" => Ok(Action::FirstTab),
            "last-tab" => Ok(Action::LastTab),
            "last-used-tab" => Ok(Action::LastUsedTab),
            "next-project" => Ok(Action::NextProject),
            "previous-project" => Ok(Action::PreviousProject),
            "first-project" => Ok(Action::FirstProject),
            "last-project" => Ok(Action::LastProject),
            "new-tab" => Ok(Action::NewTab),
            "close-tab" => Ok(Action::CloseTab),
            "toggle-chrome" => Ok(Action::ToggleChrome),
            "scroll-up" => Ok(Action::ScrollUp),
            "scroll-down" => Ok(Action::ScrollDown),
            "scroll-bottom" => Ok(Action::ScrollBottom),
            "next-waiting" => Ok(Action::NextWaiting),
            "previous-waiting" => Ok(Action::PreviousWaiting),
            "quit" => Ok(Action::Quit),
            other => bail!("{other} is not an action"),
        }
    }
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Action::ToggleMode => "normal",
            Action::Insert => "insert",
            Action::Command => "command",
            Action::Palette => "command palette",
            Action::Prefix(Prefix::Goto) => "goto",
            Action::Prefix(Prefix::Space) => "menu",
            Action::Prefix(Prefix::Next) => "next",
            Action::Prefix(Prefix::Previous) => "previous",
            Action::NextTab => "next tab",
            Action::PreviousTab => "previous tab",
            Action::FirstTab => "first tab",
            Action::LastTab => "last tab",
            Action::LastUsedTab => "last used tab",
            Action::SelectTab(_) => "that tab",
            Action::NextProject => "next project",
            Action::PreviousProject => "previous project",
            Action::FirstProject => "first project",
            Action::LastProject => "last project",
            Action::NewTab => "new tab",
            Action::CloseTab => "close tab",
            Action::ToggleChrome => "toggle the sidebar",
            Action::ScrollUp => "scroll up",
            Action::ScrollDown => "scroll down",
            Action::ScrollBottom => "jump to the bottom",
            Action::NextWaiting => "next waiting",
            Action::PreviousWaiting => "previous waiting",
            Action::Quit => "quit",
        }
    }
}

impl Display for Key {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (flag, name) in [
            (KeyModifiers::CONTROL, "ctrl+"),
            (KeyModifiers::ALT, "alt+"),
            (KeyModifiers::SHIFT, "shift+"),
        ] {
            if self.modifiers.contains(flag) {
                write!(out, "{name}")?;
            }
        }

        match self.code {
            KeyCode::Char(' ') => write!(out, "space"),
            KeyCode::Char(character) => write!(out, "{character}"),
            KeyCode::F(number) => write!(out, "f{number}"),
            other => write!(out, "{}", format!("{other:?}").to_lowercase()),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct Overrides(HashMap<String, HashMap<String, String>>);

#[derive(Debug, Clone)]
pub struct Choice {
    pub action: Action,
    pub label: &'static str,
    pub keys: String,
}

#[derive(Debug, Clone, Copy)]
enum Entry {
    One(Action, &'static str),
    Pair(Action, Action, &'static str),
}

const SUMMARY: &[Entry] = &[
    Entry::One(Action::Insert, "insert"),
    Entry::Pair(Action::PreviousTab, Action::NextTab, "tab"),
    Entry::Pair(Action::NextProject, Action::PreviousProject, "project"),
    Entry::One(Action::Prefix(Prefix::Goto), "goto"),
    Entry::One(Action::Prefix(Prefix::Space), "menu"),
    Entry::One(Action::Prefix(Prefix::Next), "waiting"),
    Entry::One(Action::Command, "command"),
];

const ORDER: &[Action] = &[
    Action::ToggleMode,
    Action::Insert,
    Action::Command,
    Action::NextTab,
    Action::PreviousTab,
    Action::LastUsedTab,
    Action::FirstTab,
    Action::LastTab,
    Action::NextProject,
    Action::PreviousProject,
    Action::FirstProject,
    Action::LastProject,
    Action::NewTab,
    Action::CloseTab,
    Action::ToggleChrome,
    Action::ScrollUp,
    Action::ScrollDown,
    Action::ScrollBottom,
    Action::NextWaiting,
    Action::PreviousWaiting,
    Action::Palette,
    Action::Quit,
];

fn named(text: &str) -> Option<KeyCode> {
    let code = match text {
        "space" => KeyCode::Char(' '),
        "enter" => KeyCode::Enter,
        "esc" => KeyCode::Esc,
        "tab" => KeyCode::Tab,
        "backtab" => KeyCode::BackTab,
        "backspace" => KeyCode::Backspace,
        "delete" => KeyCode::Delete,
        "insert" => KeyCode::Insert,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        _ => return function(text)?,
    };

    Some(code)
}

fn function(text: &str) -> Option<Option<KeyCode>> {
    let number: u8 = text.strip_prefix('f')?.parse().ok()?;

    Some((1..=12).contains(&number).then_some(KeyCode::F(number)))
}

fn single(text: &str) -> Option<KeyCode> {
    let mut characters = text.chars();
    let only = characters.next()?;

    characters.next().is_none().then_some(KeyCode::Char(only))
}

const DEFAULTS: &[(Section, &str, Action)] = &[
    (Section::Global, "ctrl+g", Action::ToggleMode),
    (Section::Normal, "i", Action::Insert),
    (Section::Normal, ":", Action::Command),
    (Section::Normal, "g", Action::Prefix(Prefix::Goto)),
    (Section::Normal, "space", Action::Prefix(Prefix::Space)),
    (Section::Normal, "]", Action::Prefix(Prefix::Next)),
    (Section::Normal, "[", Action::Prefix(Prefix::Previous)),
    (Section::Normal, "h", Action::PreviousTab),
    (Section::Normal, "left", Action::PreviousTab),
    (Section::Normal, "l", Action::NextTab),
    (Section::Normal, "right", Action::NextTab),
    (Section::Normal, "k", Action::PreviousProject),
    (Section::Normal, "up", Action::PreviousProject),
    (Section::Normal, "j", Action::NextProject),
    (Section::Normal, "down", Action::NextProject),
    (Section::Goto, "n", Action::NextTab),
    (Section::Goto, "p", Action::PreviousTab),
    (Section::Goto, "a", Action::LastUsedTab),
    (Section::Goto, "h", Action::FirstTab),
    (Section::Goto, "l", Action::LastTab),
    (Section::Goto, "g", Action::FirstProject),
    (Section::Goto, "e", Action::LastProject),
    (Section::Space, "n", Action::NewTab),
    (Section::Space, "q", Action::CloseTab),
    (Section::Space, "z", Action::ToggleChrome),
    (Section::Space, "?", Action::Palette),
    (Section::Normal, "ctrl+u", Action::ScrollUp),
    (Section::Normal, "ctrl+d", Action::ScrollDown),
    (Section::Goto, "b", Action::ScrollBottom),
    (Section::Next, "a", Action::NextWaiting),
    (Section::Previous, "a", Action::PreviousWaiting),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_cover_every_key_the_hints_promise() {
        let keymap = Keymap::default();

        assert_eq!(normal("i"), Some(Action::Insert));
        assert_eq!(normal("h"), Some(Action::PreviousTab));
        assert_eq!(normal("j"), Some(Action::NextProject));
        assert_eq!(normal("3"), Some(Action::SelectTab(2)));
        assert_eq!(
            keymap.action(Section::Goto, press("a")),
            Some(Action::LastUsedTab)
        );
        assert_eq!(
            keymap.action(Section::Next, press("a")),
            Some(Action::NextWaiting)
        );
        assert_eq!(
            keymap.action(Section::Global, press("ctrl+g")),
            Some(Action::ToggleMode)
        );
    }

    #[test]
    fn a_key_nobody_bound_does_nothing() {
        assert_eq!(normal("z"), None);
        assert_eq!(normal("f7"), None);
    }

    #[test]
    fn arrows_and_letters_reach_the_same_action() {
        assert_eq!(normal("left"), normal("h"));
        assert_eq!(normal("down"), normal("j"));
    }

    #[test]
    fn modifiers_parse_in_any_order() {
        assert_eq!(
            "ctrl+alt+x".parse::<Key>().expect("it should parse"),
            Key {
                code: KeyCode::Char('x'),
                modifiers: KeyModifiers::CONTROL | KeyModifiers::ALT,
            }
        );
    }

    #[test]
    fn a_shifted_letter_is_just_the_letter() {
        let typed = KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT);

        assert_eq!(Key::from(typed), "A".parse().expect("it should parse"));
    }

    #[test]
    fn nonsense_in_the_file_is_reported_rather_than_ignored() {
        assert!("ctrl+".parse::<Key>().is_err());
        assert!("hyper+x".parse::<Key>().is_err());
        assert!("f13".parse::<Key>().is_err());
        assert!("ab".parse::<Key>().is_err());
        assert!("teleport".parse::<Action>().is_err());
        assert!("select-tab-0".parse::<Action>().is_err());
        assert!("mystery".parse::<Section>().is_err());
    }

    #[test]
    fn tab_numbers_in_the_file_start_at_one() {
        assert_eq!(
            "select-tab-1".parse::<Action>().expect("it should parse"),
            Action::SelectTab(0)
        );
    }

    #[test]
    fn the_hint_reads_back_the_keys_that_are_actually_bound() {
        let keymap = Keymap::default();

        assert_eq!(
            keymap.hint(Section::Space),
            "n new tab  q close tab  z toggle the sidebar  ? command palette"
        );
        assert_eq!(keymap.hint(Section::Next), "a next waiting");
        assert_eq!(
            keymap.hint(Section::Normal),
            "i insert  h/l tab  j/k project  g goto  space menu  ] waiting  : command"
        );
    }

    #[test]
    fn unbinding_a_default_takes_it_out_of_the_hint() {
        let mut keymap = Keymap::default();

        keymap
            .bindings
            .remove(&(Section::Space, "n".parse().expect("it should parse")));

        assert_eq!(
            keymap.hint(Section::Space),
            "q close tab  z toggle the sidebar  ? command palette"
        );
    }

    #[test]
    fn rebinding_changes_the_hint_too() {
        let mut keymap = Keymap::default();
        let key: Key = "w".parse().expect("it should parse");

        keymap
            .bindings
            .remove(&(Section::Space, "n".parse().expect("it should parse")));
        keymap
            .bindings
            .insert((Section::Space, key), Action::NewTab);

        assert_eq!(
            keymap.hint(Section::Space),
            "w new tab  q close tab  z toggle the sidebar  ? command palette"
        );
    }

    #[test]
    fn the_palette_spells_out_the_whole_key_sequence() {
        let keymap = Keymap::default();
        let choices = keymap.palette();

        let keys = |action| {
            choices
                .iter()
                .find(|choice| choice.action == action)
                .map(|choice| choice.keys.as_str())
        };

        assert_eq!(keys(Action::Insert), Some("i"));
        assert_eq!(keys(Action::LastUsedTab), Some("g a"));
        assert_eq!(keys(Action::NewTab), Some("space n"));
        assert_eq!(keys(Action::NextWaiting), Some("] a"));
        assert_eq!(keys(Action::ToggleMode), Some("ctrl+g"));
    }

    #[test]
    fn the_palette_leaves_out_itself_and_anything_unbound() {
        let keymap = Keymap::default();
        let choices = keymap.palette();

        assert!(
            !choices
                .iter()
                .any(|choice| choice.action == Action::Palette)
        );
        assert!(!choices.iter().any(|choice| choice.action == Action::Quit));
    }

    #[test]
    fn the_palette_follows_a_rebind() {
        let mut keymap = Keymap::default();
        keymap.bindings.insert(
            (Section::Normal, "g".parse().expect("it should parse")),
            Action::Prefix(Prefix::Goto),
        );
        keymap.bindings.insert(
            (Section::Normal, "m".parse().expect("it should parse")),
            Action::Prefix(Prefix::Goto),
        );
        keymap
            .bindings
            .remove(&(Section::Normal, "g".parse().expect("it should parse")));

        let choices = keymap.palette();
        let goto = choices
            .iter()
            .find(|choice| choice.action == Action::LastUsedTab)
            .expect("goto last used should be listed");

        assert_eq!(goto.keys, "m a");
    }

    fn normal(key: &str) -> Option<Action> {
        Keymap::default().action(Section::Normal, press(key))
    }

    fn press(key: &str) -> KeyEvent {
        let parsed: Key = key.parse().expect("the test key should parse");

        KeyEvent::new(parsed.code, parsed.modifiers)
    }
}
