use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::config;

const FILE: &str = "layout.toml";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,

    #[serde(default, rename = "workspace")]
    pub workspaces: Vec<Workspace>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub project: String,

    #[serde(default)]
    pub active: usize,

    #[serde(default, rename = "tab")]
    pub tabs: Vec<Tab>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    pub program: String,

    #[serde(default)]
    pub args: Vec<String>,
}

impl Layout {
    pub fn load() -> Result<Self> {
        config::read(FILE)
    }

    pub fn save(&self) -> Result<()> {
        config::write(FILE, self)
    }

    pub fn take(&mut self, project: &str) -> Option<Workspace> {
        let index = self
            .workspaces
            .iter()
            .position(|workspace| workspace.project == project)?;

        Some(self.workspaces.remove(index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_survives_a_toml_round_trip() {
        let layout = sample();

        let text = toml::to_string_pretty(&layout).expect("the layout should serialize");
        let parsed: Layout = toml::from_str(&text).expect("the layout should parse");

        assert_eq!(parsed, layout);
    }

    #[test]
    fn an_empty_file_reads_as_an_empty_layout() {
        let layout: Layout = toml::from_str("").expect("an empty file should parse");

        assert_eq!(layout, Layout::default());
    }

    #[test]
    fn taking_a_workspace_removes_it() {
        let mut layout = sample();

        let taken = layout.take("muxlo").expect("the workspace should be there");

        assert_eq!(taken.project, "muxlo");
        assert_eq!(taken.active, 1);
        assert_eq!(taken.tabs.len(), 2);
        assert!(layout.take("muxlo").is_none());
        assert_eq!(layout.workspaces.len(), 1);
    }

    fn sample() -> Layout {
        Layout {
            active: Some("muxlo".to_string()),
            workspaces: vec![
                Workspace {
                    project: "muxlo".to_string(),
                    active: 1,
                    tabs: vec![
                        Tab {
                            program: "sh".to_string(),
                            args: Vec::new(),
                        },
                        Tab {
                            program: "vim".to_string(),
                            args: vec!["-u".to_string(), "NONE".to_string()],
                        },
                    ],
                },
                Workspace {
                    project: "notes".to_string(),
                    active: 0,
                    tabs: Vec::new(),
                },
            ],
        }
    }
}
