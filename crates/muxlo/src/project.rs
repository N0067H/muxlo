use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::config;

const FILE: &str = "projects.toml";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub path: PathBuf,

    #[serde(default, rename = "tab", skip_serializing_if = "Vec::is_empty")]
    pub tabs: Vec<Tab>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    pub program: String,

    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registry {
    #[serde(default, rename = "project")]
    projects: Vec<Project>,
}

impl Registry {
    pub fn load() -> Result<Self> {
        config::read(FILE)
    }

    pub fn save(&self) -> Result<()> {
        config::write(FILE, self)
    }

    pub fn projects(&self) -> &[Project] {
        &self.projects
    }

    pub fn find(&self, name: &str) -> Option<&Project> {
        self.projects.iter().find(|project| project.name == name)
    }

    pub fn add(&mut self, path: &Path, name: Option<String>) -> Result<Project> {
        let path = path
            .canonicalize()
            .with_context(|| format!("could not resolve {}", path.display()))?;

        if !path.is_dir() {
            bail!("{} is not a directory", path.display());
        }

        let name = match name {
            Some(name) => name,
            None => directory_name(&path)?,
        };

        if self.find(&name).is_some() {
            bail!("a project named {name} is already registered");
        }

        let project = Project {
            name,
            path,
            tabs: Vec::new(),
        };
        self.projects.push(project.clone());

        Ok(project)
    }

    pub fn remove(&mut self, name: &str) -> Result<Project> {
        let index = self
            .projects
            .iter()
            .position(|project| project.name == name)
            .with_context(|| format!("no project named {name}"))?;

        Ok(self.projects.remove(index))
    }
}

fn directory_name(path: &Path) -> Result<String> {
    path.file_name()
        .and_then(OsStr::to_str)
        .map(str::to_string)
        .with_context(|| format!("could not take a project name from {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_takes_its_name_from_the_directory() {
        let mut registry = Registry::default();

        let project = registry
            .add(&source_directory(), None)
            .expect("the directory should register");

        assert_eq!(project.name, "src");
        assert!(project.path.is_absolute());
        assert_eq!(registry.find("src"), Some(&project));
    }

    #[test]
    fn two_projects_cannot_share_a_name() {
        let mut registry = Registry::default();
        let path = source_directory();

        registry
            .add(&path, None)
            .expect("the first should register");

        assert!(registry.add(&path, Some("src".to_string())).is_err());
        assert_eq!(registry.projects().len(), 1);
    }

    #[test]
    fn a_file_is_not_a_project() {
        let mut registry = Registry::default();
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");

        assert!(registry.add(&manifest, None).is_err());
        assert!(registry.projects().is_empty());
    }

    #[test]
    fn removing_a_project_hands_it_back() {
        let mut registry = Registry::default();
        registry
            .add(&source_directory(), None)
            .expect("the directory should register");

        let removed = registry.remove("src").expect("the project should be there");

        assert_eq!(removed.name, "src");
        assert!(registry.projects().is_empty());
        assert!(registry.remove("src").is_err());
    }

    #[test]
    fn a_project_can_carry_a_tab_preset() {
        let registry: Registry = toml::from_str(
            r#"
            [[project]]
            name = "muxlo"
            path = "/tmp"

            [[project.tab]]
            program = "zsh"

            [[project.tab]]
            program = "vim"
            args = ["-u", "NONE"]
            "#,
        )
        .expect("the preset should parse");

        let tabs = &registry.projects()[0].tabs;

        assert_eq!(tabs.len(), 2);
        assert_eq!(tabs[1].program, "vim");
        assert_eq!(tabs[1].args, vec!["-u", "NONE"]);
    }

    #[test]
    fn a_project_without_a_preset_writes_none_back() {
        let mut registry = Registry::default();
        registry
            .add(&source_directory(), None)
            .expect("the directory should register");

        let text = toml::to_string_pretty(&registry).expect("the list should serialize");

        assert!(!text.contains("tab"), "{text}");
    }

    #[test]
    fn the_list_survives_a_toml_round_trip() {
        let mut registry = Registry::default();
        registry
            .add(&source_directory(), Some("one".to_string()))
            .expect("the directory should register");
        registry
            .add(&source_directory(), Some("two".to_string()))
            .expect("the directory should register");

        let text = toml::to_string_pretty(&registry).expect("the list should serialize");
        let parsed: Registry = toml::from_str(&text).expect("the list should parse");

        assert_eq!(parsed, registry);
    }

    #[test]
    fn an_empty_file_reads_as_an_empty_list() {
        let registry: Registry = toml::from_str("").expect("an empty file should parse");

        assert!(registry.projects().is_empty());
    }

    fn source_directory() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
    }
}
