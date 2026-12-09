use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::app::Mode;
use crate::config;

const FILE: &str = "hooks.toml";

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hooks {
    normal: Option<Hook>,
    insert: Option<Hook>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Hook {
    program: String,

    #[serde(default)]
    args: Vec<String>,
}

impl Hooks {
    pub fn load() -> Result<Self> {
        config::read(FILE)
    }

    pub fn run(&self, mode: Mode) -> Result<()> {
        let hook = match mode {
            Mode::Insert => self.insert.as_ref(),
            Mode::Normal(_) => self.normal.as_ref(),
            Mode::Command | Mode::Palette => None,
        };

        let Some(hook) = hook else {
            return Ok(());
        };

        let status = Command::new(&hook.program)
            .args(&hook.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .with_context(|| format!("could not run {}", hook.program))?;

        if !status.success() {
            bail!("{} ended with {status}", hook.program);
        }

        Ok(())
    }
}
