use std::env;
use std::io::{BufReader, BufWriter};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use muxlo_protocol::frame;
use muxlo_protocol::message::{
    AgentState, Request, Response, Scroll, SessionId, SessionInfo, Spawn, Status,
};
use muxlo_protocol::screen::{Screen, TerminalSize};
use muxlo_protocol::socket;

const DAEMON: &str = "muxlod";
const STARTUP: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_millis(25);

pub struct Client {
    reader: BufReader<UnixStream>,
    writer: BufWriter<UnixStream>,
}

impl Client {
    pub fn connect() -> Result<Self> {
        let mut client = Self::open(reach()?)?;

        client
            .ask(&Request::Hello {
                version: frame::VERSION,
            })
            .context("run muxlo daemon stop to end the one that is running, then start again")?;

        Ok(client)
    }

    pub fn connect_or_start() -> Result<Self> {
        if let Ok(client) = Self::connect() {
            return Ok(client);
        }

        start()?;

        Self::connect()
    }

    pub fn status(&mut self) -> Result<Status> {
        match self.ask(&Request::Status)? {
            Response::Status(status) => Ok(status),
            other => unexpected(other),
        }
    }

    pub fn shutdown(&mut self) -> Result<()> {
        self.ask(&Request::Shutdown)?;

        Ok(())
    }

    pub fn sessions(&mut self) -> Result<Vec<SessionInfo>> {
        match self.ask(&Request::Sessions)? {
            Response::Sessions(sessions) => Ok(sessions),
            other => unexpected(other),
        }
    }

    pub fn spawn(&mut self, spawn: Spawn) -> Result<SessionId> {
        match self.ask(&Request::Spawn(spawn))? {
            Response::Spawned(id) => Ok(id),
            other => unexpected(other),
        }
    }

    pub fn input(&mut self, id: SessionId, bytes: Vec<u8>) -> Result<()> {
        self.ask(&Request::Input { id, bytes })?;

        Ok(())
    }

    pub fn resize(&mut self, id: SessionId, size: TerminalSize) -> Result<()> {
        self.ask(&Request::Resize { id, size })?;

        Ok(())
    }

    pub fn screen(&mut self, id: SessionId, since: u64, wait: Duration) -> Result<Option<Screen>> {
        match self.ask(&Request::Screen { id, since, wait })? {
            Response::Screen(screen) => Ok(Some(screen)),
            Response::Unchanged => Ok(None),
            other => unexpected(other),
        }
    }

    pub fn wake(&mut self, id: SessionId) -> Result<()> {
        self.ask(&Request::Wake { id })?;

        Ok(())
    }

    pub fn scroll(&mut self, id: SessionId, how: Scroll) -> Result<()> {
        self.ask(&Request::Scroll { id, how })?;

        Ok(())
    }

    pub fn kill(&mut self, id: SessionId) -> Result<()> {
        self.ask(&Request::Kill { id })?;

        Ok(())
    }

    pub fn agent(&mut self, id: SessionId, state: Option<AgentState>) -> Result<()> {
        self.ask(&Request::Agent { id, state })?;

        Ok(())
    }

    fn open(stream: UnixStream) -> Result<Self> {
        let writer = BufWriter::new(
            stream
                .try_clone()
                .context("could not split the daemon connection")?,
        );

        Ok(Self {
            reader: BufReader::new(stream),
            writer,
        })
    }

    fn ask(&mut self, request: &Request) -> Result<Response> {
        frame::write(&mut self.writer, request)?;

        let response: Response = frame::read(&mut self.reader)?
            .context("the daemon closed the connection without answering")?;

        response.into_result()
    }
}

pub fn stop() -> Result<()> {
    Client::open(reach()?)?.shutdown()
}

fn reach() -> Result<UnixStream> {
    let path = socket::path()?;

    UnixStream::connect(&path)
        .with_context(|| format!("no daemon is listening on {}", path.display()))
}

pub fn start() -> Result<()> {
    let path = socket::prepare()?;

    Command::new(daemon())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .with_context(|| format!("could not start {DAEMON}"))?;

    let deadline = Instant::now() + STARTUP;

    while Instant::now() < deadline {
        if UnixStream::connect(&path).is_ok() {
            return Ok(());
        }

        thread::sleep(RETRY);
    }

    bail!("{DAEMON} did not start listening on {}", path.display())
}

fn daemon() -> PathBuf {
    let beside = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|directory| directory.join(DAEMON)))
        .filter(|candidate| candidate.is_file());

    beside.unwrap_or_else(|| PathBuf::from(DAEMON))
}

fn unexpected<T>(response: Response) -> Result<T> {
    bail!("the daemon answered with {response:?}")
}
