use std::fs;
use std::thread;
use std::time::Duration;

use anyhow::Result;
use muxlo_protocol::screen::TerminalSize;
use muxlod::session::{Session, SessionConfig};

const SIZE: TerminalSize = TerminalSize {
    rows: 50,
    cols: 200,
};

fn main() -> Result<()> {
    report("nothing spawned yet");

    let mut idle = Vec::new();

    for _ in 0..10 {
        let mut config = SessionConfig::new("sh", SIZE);
        config.args = vec!["-c".to_string(), "exec sleep 600".to_string()];

        idle.push(Session::spawn("idle".to_string(), config)?);
    }

    thread::sleep(Duration::from_millis(500));
    report("10 idle sessions");

    let width = 180;
    let mut config = SessionConfig::new("sh", SIZE);
    config.args = vec![
        "-c".to_string(),
        format!("yes {} | head -n 10000", "x".repeat(width)),
    ];

    let full = Session::spawn("full".to_string(), config)?;
    full.wait()?;
    thread::sleep(Duration::from_millis(500));

    report("plus one session with its 10k line scrollback full");

    drop(idle);
    drop(full);

    Ok(())
}

fn report(what: &str) {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let rss = status
        .lines()
        .find(|line| line.starts_with("VmRSS"))
        .unwrap_or("VmRSS: ?");

    println!(
        "{what:<50} {}",
        rss.split_whitespace().skip(1).collect::<Vec<_>>().join(" ")
    );
}
