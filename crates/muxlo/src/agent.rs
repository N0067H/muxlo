use std::env;
use std::io::{self, Read};

use anyhow::{Context, Result};
use muxlo_protocol::message::{AgentState, SessionId};
use serde::Deserialize;

use crate::client::Client;

const SESSION: &str = "MUXLO_SESSION";

pub fn claude() -> Result<()> {
    let mut payload = String::new();

    io::stdin()
        .read_to_string(&mut payload)
        .context("could not read the hook payload")?;

    let hook: ClaudeHook =
        serde_json::from_str(&payload).context("could not read the hook payload")?;

    report(claude_state(&hook))
}

pub fn codex(payload: &str) -> Result<()> {
    let notification: CodexNotification =
        serde_json::from_str(payload).context("could not read the notification")?;

    report(codex_state(&notification))
}

pub fn setup() {
    println!("{SETUP}");
}

pub fn name(state: AgentState) -> &'static str {
    match state {
        AgentState::Working => "working",
        AgentState::Waiting => "waiting",
        AgentState::Done => "done",
        AgentState::Failed => "failed",
    }
}

#[derive(Debug, Deserialize)]
struct ClaudeHook {
    hook_event_name: String,

    #[serde(default)]
    notification_type: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CodexNotification {
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Report {
    State(AgentState),
    Clear,
    Ignore,
}

fn claude_state(hook: &ClaudeHook) -> Report {
    match hook.hook_event_name.as_str() {
        "UserPromptSubmit" => Report::State(AgentState::Working),
        "Notification" => match hook.notification_type.as_deref() {
            Some("permission_prompt") => Report::State(AgentState::Waiting),
            _ => Report::Ignore,
        },
        "Stop" => Report::State(AgentState::Done),
        "StopFailure" => Report::State(AgentState::Failed),
        "SessionEnd" => Report::Clear,
        _ => Report::Ignore,
    }
}

fn codex_state(notification: &CodexNotification) -> Report {
    match notification.kind.as_str() {
        "agent-turn-complete" => Report::State(AgentState::Done),
        _ => Report::Ignore,
    }
}

fn report(report: Report) -> Result<()> {
    let state = match report {
        Report::State(state) => Some(state),
        Report::Clear => None,
        Report::Ignore => return Ok(()),
    };

    let id = session()?;

    Client::connect()?.agent(id, state)
}

fn session() -> Result<SessionId> {
    let raw =
        env::var(SESSION).with_context(|| format!("{SESSION} is not set by a muxlo session"))?;

    let id = raw
        .parse()
        .with_context(|| format!("{SESSION} holds {raw}, which is not a session id"))?;

    Ok(SessionId(id))
}

const SETUP: &str = r#"Claude Code reports through hooks. Add this to ~/.claude/settings.json:

  {
    "hooks": {
      "UserPromptSubmit": [{"hooks": [{"type": "command", "command": "muxlo agent claude"}]}],
      "Notification":     [{"hooks": [{"type": "command", "command": "muxlo agent claude"}]}],
      "Stop":             [{"hooks": [{"type": "command", "command": "muxlo agent claude"}]}],
      "StopFailure":      [{"hooks": [{"type": "command", "command": "muxlo agent claude"}]}],
      "SessionEnd":       [{"hooks": [{"type": "command", "command": "muxlo agent claude"}]}]
    }
  }

Codex reports through notify. Add this to ~/.codex/config.toml:

  notify = ["muxlo", "agent", "codex"]

Both read MUXLO_SESSION, which muxlo sets on every session it starts, so a
program run outside muxlo reports nothing and changes nothing."#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_hooks_map_onto_the_shared_states() {
        assert_eq!(state("UserPromptSubmit", None), working());
        assert_eq!(state("Notification", Some("permission_prompt")), waiting());
        assert_eq!(state("Stop", None), done());
        assert_eq!(
            state("StopFailure", None),
            Report::State(AgentState::Failed)
        );
        assert_eq!(state("SessionEnd", None), Report::Clear);
    }

    #[test]
    fn a_notification_that_is_not_a_permission_prompt_leaves_the_state_alone() {
        assert_eq!(state("Notification", Some("auth_success")), Report::Ignore);
        assert_eq!(state("Notification", None), Report::Ignore);
    }

    #[test]
    fn hooks_we_do_not_map_leave_the_state_alone() {
        assert_eq!(state("PreToolUse", None), Report::Ignore);
        assert_eq!(state("SessionStart", None), Report::Ignore);
    }

    #[test]
    fn codex_turn_completion_means_it_is_our_move() {
        assert_eq!(codex_state(&notification("agent-turn-complete")), done());
        assert_eq!(codex_state(&notification("something-else")), Report::Ignore);
    }

    #[test]
    fn both_agents_are_read_from_their_own_wire_shape() {
        let hook: ClaudeHook = serde_json::from_str(
            r#"{"session_id":"abc","cwd":"/tmp","hook_event_name":"Stop","tool_calls":3}"#,
        )
        .expect("the hook payload should parse");

        let notification: CodexNotification = serde_json::from_str(
            r#"{"type":"agent-turn-complete","thread-id":"t","turn-id":"1","cwd":"/tmp"}"#,
        )
        .expect("the notification should parse");

        assert_eq!(claude_state(&hook), done());
        assert_eq!(codex_state(&notification), done());
    }

    fn working() -> Report {
        Report::State(AgentState::Working)
    }

    fn waiting() -> Report {
        Report::State(AgentState::Waiting)
    }

    fn done() -> Report {
        Report::State(AgentState::Done)
    }

    fn state(event: &str, notification: Option<&str>) -> Report {
        claude_state(&ClaudeHook {
            hook_event_name: event.to_string(),
            notification_type: notification.map(str::to_string),
        })
    }

    fn notification(kind: &str) -> CodexNotification {
        CodexNotification {
            kind: kind.to_string(),
        }
    }
}
