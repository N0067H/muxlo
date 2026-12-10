use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::screen::{Screen, TerminalSize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SessionId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    Hello {
        version: u16,
    },
    Status,
    Shutdown,
    Sessions,
    Spawn(Spawn),
    Input {
        id: SessionId,
        bytes: Vec<u8>,
    },
    Resize {
        id: SessionId,
        size: TerminalSize,
    },
    Screen {
        id: SessionId,
        since: u64,
        wait: Duration,
    },
    Scroll {
        id: SessionId,
        how: Scroll,
    },
    Kill {
        id: SessionId,
    },
    Agent {
        id: SessionId,
        state: Option<AgentState>,
    },
    Wake {
        id: SessionId,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scroll {
    Up(u16),
    Down(u16),
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentState {
    Working,
    Waiting,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Response {
    Done,
    Status(Status),
    Sessions(Vec<SessionInfo>),
    Spawned(SessionId),
    Screen(Screen),
    Unchanged,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spawn {
    pub label: String,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub size: TerminalSize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: SessionId,
    pub label: String,
    pub program: String,
    pub args: Vec<String>,
    pub running: bool,
    pub agent: Option<AgentState>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub version: u16,
    pub pid: u32,
    pub sessions: usize,
}

impl Response {
    pub fn into_result(self) -> anyhow::Result<Self> {
        match self {
            Response::Failed(message) => Err(anyhow::anyhow!(message)),
            other => Ok(other),
        }
    }
}
