use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::app::Mode;
use crate::config;

const FILE: &str = "hooks.toml";
const PATIENCE: Duration = Duration::from_secs(1);
const POLL: Duration = Duration::from_millis(5);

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

        let child = Command::new(&hook.program)
            .args(&hook.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("could not run {}", hook.program))?;

        wait_briefly(child, &hook.program)
    }
}

fn wait_briefly(mut child: Child, program: &str) -> Result<()> {
    let deadline = Instant::now() + PATIENCE;

    loop {
        let waited = child
            .try_wait()
            .with_context(|| format!("could not wait for {program}"))?;

        match waited {
            Some(status) if status.success() => return Ok(()),
            Some(status) => bail!("{program} ended with {status}"),
            None => {}
        }

        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();

            bail!("{program} took longer than a second, so it was stopped");
        }

        thread::sleep(POLL);
    }
}
