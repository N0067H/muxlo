use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use muxlo_protocol::message::SessionId;
use muxlo_protocol::screen::Screen;
use ratatui::crossterm::event::{self, Event};

use crate::client::Client;

const PATIENCE: Duration = Duration::from_secs(1);
const FRAME: Duration = Duration::from_millis(16);

pub struct Feed {
    signals: Receiver<Signal>,
    targets: Sender<Option<Watched>>,
}

impl Feed {
    pub fn start(client: Client) -> Result<Self> {
        let (signals, arriving) = mpsc::sync_channel(1);
        let (targets, wanted) = mpsc::channel();

        thread::Builder::new()
            .name("muxlo-input".to_string())
            .spawn({
                let signals = signals.clone();

                move || read_input(&signals)
            })
            .context("could not start the input thread")?;

        thread::Builder::new()
            .name("muxlo-screen".to_string())
            .spawn(move || watch(client, &wanted, &signals))
            .context("could not start the screen thread")?;

        Ok(Self {
            signals: arriving,
            targets,
        })
    }

    pub fn watch(&self, target: Option<Watched>) {
        let _ = self.targets.send(target);
    }

    pub fn next(&self, patience: Duration) -> Result<Option<Signal>> {
        match self.signals.recv_timeout(patience) {
            Ok(signal) => Ok(Some(signal)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => bail!("nothing is feeding the interface"),
        }
    }
}

pub enum Signal {
    Terminal(Event),
    Frame(SessionId, Screen),
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Watched {
    pub id: SessionId,
    pub since: u64,
}

fn read_input(signals: &SyncSender<Signal>) {
    loop {
        let Ok(event) = event::read() else {
            let _ = signals.send(Signal::Ended);

            return;
        };

        if signals.send(Signal::Terminal(event)).is_err() {
            return;
        }
    }
}

fn watch(mut client: Client, wanted: &Receiver<Option<Watched>>, signals: &SyncSender<Signal>) {
    let mut target = None;
    let mut drawn = Instant::now() - FRAME;

    loop {
        while let Ok(next) = wanted.try_recv() {
            target = next;
        }

        let Some(watched) = target else {
            match wanted.recv() {
                Ok(next) => target = next,
                Err(_) => return,
            }

            continue;
        };

        let elapsed = drawn.elapsed();

        if elapsed < FRAME {
            thread::sleep(FRAME - elapsed);
        }

        match client.screen(watched.id, watched.since, PATIENCE) {
            Ok(Some(screen)) => {
                drawn = Instant::now();
                target = Some(Watched {
                    id: watched.id,
                    since: screen.revision,
                });

                if signals.send(Signal::Frame(watched.id, screen)).is_err() {
                    return;
                }
            }
            Ok(None) => {}
            Err(_) => return,
        }
    }
}
