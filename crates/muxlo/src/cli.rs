use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use muxlo_protocol::message::SessionId;

use crate::agent;
use crate::app;
use crate::client::{self, Client};
use crate::project::Registry;

pub fn run() -> Result<()> {
    match Cli::parse().command {
        None => app::run(),
        Some(Command::Project { action }) => project(action),
        Some(Command::Daemon { action }) => daemon(action),
        Some(Command::Session { action }) => session(action),
        Some(Command::Agent { action }) => report(action),
    }
}

#[derive(Parser)]
#[command(
    name = "muxlo",
    version,
    about = "Project-first, agent-aware terminal multiplexer",
    long_about = "Run muxlo with no command to open the workspace."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "Work with the project list")]
    Project {
        #[command(subcommand)]
        action: ProjectAction,
    },

    #[command(about = "Work with the session daemon")]
    Daemon {
        #[command(subcommand)]
        action: DaemonAction,
    },

    #[command(about = "Work with the running sessions")]
    Session {
        #[command(subcommand)]
        action: SessionAction,
    },

    #[command(about = "Report agent state from a hook, or print how to set one up")]
    Agent {
        #[command(subcommand)]
        action: AgentAction,
    },
}

#[derive(Subcommand)]
enum AgentAction {
    #[command(about = "Read a Claude Code hook payload on stdin")]
    Claude,

    #[command(about = "Read a Codex notification given as an argument")]
    Codex {
        #[arg(help = "The notification Codex passes to the notify program")]
        payload: String,
    },

    #[command(about = "Print the configuration each agent needs")]
    Setup,
}

#[derive(Subcommand)]
enum DaemonAction {
    #[command(about = "Start the daemon if it is not already running")]
    Start,

    #[command(about = "Ask the daemon to shut down and drop its sessions")]
    Stop,

    #[command(about = "Report whether a daemon is listening")]
    Status,
}

#[derive(Subcommand)]
enum SessionAction {
    #[command(about = "Print every session the daemon holds")]
    List,

    #[command(about = "End a session and drop it")]
    Kill {
        #[arg(help = "Id of the session to end")]
        id: u64,
    },
}

#[derive(Subcommand)]
enum ProjectAction {
    #[command(about = "Register a directory as a project")]
    Add {
        #[arg(help = "Directory to register, defaults to the working directory")]
        path: Option<PathBuf>,

        #[arg(
            long,
            help = "Name to register it under, defaults to the directory name"
        )]
        name: Option<String>,
    },

    #[command(about = "Print every registered project")]
    List,

    #[command(about = "Drop a project from the list")]
    Remove {
        #[arg(help = "Name of the project to drop")]
        name: String,
    },
}

fn project(action: ProjectAction) -> Result<()> {
    let mut registry = Registry::load()?;

    match action {
        ProjectAction::Add { path, name } => {
            let path = path.unwrap_or_else(|| PathBuf::from("."));
            let project = registry.add(&path, name)?;

            registry.save()?;
            println!("added {} {}", project.name, project.path.display());
        }
        ProjectAction::List => list(&registry),
        ProjectAction::Remove { name } => {
            let project = registry.remove(&name)?;

            registry.save()?;
            println!("removed {}", project.name);
        }
    }

    Ok(())
}

fn report(action: AgentAction) -> Result<()> {
    match action {
        AgentAction::Setup => {
            agent::setup();

            return Ok(());
        }
        AgentAction::Claude => quietly(agent::claude()),
        AgentAction::Codex { payload } => quietly(agent::codex(&payload)),
    }

    Ok(())
}

fn quietly(outcome: Result<()>) {
    if let Err(error) = outcome {
        eprintln!("muxlo: {error:#}");
    }
}

fn daemon(action: DaemonAction) -> Result<()> {
    match action {
        DaemonAction::Start => match Client::connect() {
            Ok(mut client) => {
                let status = client.status()?;

                println!("already running, pid {}", status.pid);
            }
            Err(_) => {
                client::start()?;

                println!("started");
            }
        },
        DaemonAction::Stop => {
            Client::connect()?.shutdown()?;

            println!("stopped");
        }
        DaemonAction::Status => match Client::connect() {
            Ok(mut client) => {
                let status = client.status()?;

                println!(
                    "running  pid {}  protocol {}  {} sessions",
                    status.pid, status.version, status.sessions
                );
            }
            Err(_) => println!("not running"),
        },
    }

    Ok(())
}

fn session(action: SessionAction) -> Result<()> {
    let mut client = Client::connect()?;

    match action {
        SessionAction::List => {
            for session in client.sessions()? {
                let state = if session.running { "running" } else { "exited" };
                let agent = session.agent.map_or("-", agent::name);
                let command = [vec![session.program], session.args].concat().join(" ");

                println!(
                    "{:>4}  {state:<8}  {agent:<8}  {:<16}  {command}",
                    session.id.0, session.label
                );
            }
        }
        SessionAction::Kill { id } => {
            client.kill(SessionId(id))?;

            println!("killed {id}");
        }
    }

    Ok(())
}

fn list(registry: &Registry) {
    let width = registry
        .projects()
        .iter()
        .map(|project| project.name.chars().count())
        .max()
        .unwrap_or(0);

    for project in registry.projects() {
        println!("{:width$}  {}", project.name, project.path.display());
    }
}
