use std::time::{Duration, Instant};

use anyhow::Result;
use muxlo_protocol::screen::TerminalSize;
use muxlod::session::{Session, SessionConfig};

const SIZE: TerminalSize = TerminalSize {
    rows: 50,
    cols: 200,
};

fn revision(session: &Session) -> u64 {
    session
        .screen(0, Duration::ZERO)
        .ok()
        .flatten()
        .map_or(0, |screen| screen.revision)
}

fn main() -> Result<()> {
    let lines: usize = std::env::args()
        .nth(1)
        .and_then(|given| given.parse().ok())
        .unwrap_or(200_000);

    let width = 180;
    let bytes = lines * (width + 1);

    let mut config = SessionConfig::new("sh", SIZE);
    config.args = vec![
        "-c".to_string(),
        format!("yes {} | head -n {lines}", "x".repeat(width)),
    ];

    let started = Instant::now();
    let session = Session::spawn("throughput".to_string(), config)?;
    session.wait()?;

    let mut settled = Instant::now();
    let mut last = revision(&session);

    while settled.elapsed().as_millis() < 200 {
        let now = revision(&session);

        if now != last {
            last = now;
            settled = Instant::now();
        }
    }

    let elapsed = started.elapsed() - Duration::from_millis(200);
    let megabytes = bytes as f64 / 1_048_576.0;

    println!(
        "{lines} lines, {megabytes:.1} MiB in {:.2}s  =  {:.1} MiB/s",
        elapsed.as_secs_f64(),
        megabytes / elapsed.as_secs_f64()
    );

    Ok(())
}
