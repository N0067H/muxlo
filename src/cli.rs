use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};

use crate::app;
use crate::project::Registry;

pub fn run() -> Result<()> {
    match Cli::parse().command {
        None => app::run(),
        Some(Command::Project { action }) => project(action),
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
