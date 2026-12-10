use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::{Dimensions, Scroll as Scrolling};
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
use anyhow::{Context, Result, anyhow};
use muxlo_protocol::message::{AgentState, Scroll, SessionId};
use muxlo_protocol::screen::{Screen, TerminalSize};
use portable_pty::{
    Child, ChildKiller, CommandBuilder, ExitStatus, MasterPty, PtySize, native_pty_system,
};

pub mod screen;

pub const DEFAULT_SCROLLBACK: usize = 10_000;

const READ_BUFFER: usize = 8192;

#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub size: TerminalSize,
    pub scrollback: usize,
}

#[derive(Default)]
pub struct Manager {
    sessions: HashMap<SessionId, Arc<Session>>,
    last_id: u64,
}

impl Manager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn spawn(&mut self, label: String, config: SessionConfig) -> Result<SessionId> {
        self.last_id += 1;
        let id = SessionId(self.last_id);

        let mut config = config;
        config
            .env
            .push(("MUXLO_SESSION".to_string(), id.0.to_string()));

        let session = Session::spawn(label, config)?;
        self.sessions.insert(id, Arc::new(session));

        Ok(id)
    }

    pub fn get(&self, id: SessionId) -> Option<&Arc<Session>> {
        self.sessions.get(&id)
    }

    pub fn remove(&mut self, id: SessionId) -> Option<Arc<Session>> {
        self.sessions.remove(&id)
    }

    pub fn ids(&self) -> Vec<SessionId> {
        let mut ids: Vec<SessionId> = self.sessions.keys().copied().collect();
        ids.sort_unstable();

        ids
    }
}

pub struct Session {
    pub label: String,
    pub config: SessionConfig,
    agent: Mutex<Option<AgentState>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    terminal: Arc<Terminal>,
    reaper: Arc<Mutex<Reaper>>,
    exit: Arc<ExitSlot>,
    size: Mutex<TerminalSize>,
}

impl Session {
    pub fn spawn(label: String, config: SessionConfig) -> Result<Self> {
        let pair = native_pty_system()
            .openpty(pty_size(config.size))
            .context("could not open a pty")?;

        let child = pair
            .slave
            .spawn_command(config.command())
            .with_context(|| format!("could not start {}", config.program))?;

        drop(pair.slave);

        let reaper = Arc::new(Mutex::new(Reaper {
            killer: child.clone_killer(),
            reaped: false,
        }));
        let reader = pair
            .master
            .try_clone_reader()
            .context("could not read from the pty")?;
        let writer = pair
            .master
            .take_writer()
            .context("could not write to the pty")?;

        let terminal = Arc::new(Terminal {
            display: Mutex::new(Display {
                term: Term::new(
                    Config {
                        scrolling_history: config.scrollback,
                        ..Config::default()
                    },
                    &Grid(config.size),
                    VoidListener,
                ),
                revision: 1,
                wakes: 0,
            }),
            changed: Condvar::new(),
        });
        let exit = Arc::new(ExitSlot::default());

        thread::Builder::new()
            .name(format!("muxlo-pty-{}", config.program))
            .spawn({
                let terminal = Arc::clone(&terminal);
                let exit = Arc::clone(&exit);
                let reaper = Arc::clone(&reaper);
                move || pump(reader, child, &terminal, &exit, &reaper)
            })
            .context("could not start the pty reader thread")?;

        Ok(Self {
            label,
            agent: Mutex::new(None),
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
            terminal,
            reaper,
            exit,
            size: Mutex::new(config.size),
            config,
        })
    }

    pub fn write_input(&self, bytes: &[u8]) -> Result<()> {
        let mut writer = self
            .writer
            .lock()
            .map_err(|_| anyhow!("the pty writer is poisoned"))?;

        writer
            .write_all(bytes)
            .context("could not send input to the child process")?;
        writer
            .flush()
            .context("could not flush input to the child process")?;

        Ok(())
    }

    pub fn resize(&self, size: TerminalSize) -> Result<()> {
        self.master
            .lock()
            .map_err(|_| anyhow!("the pty handle is poisoned"))?
            .resize(pty_size(size))
            .context("could not resize the pty")?;

        let mut display = self.terminal.display()?;

        display.term.resize(Grid(size));
        display.revision += 1;
        drop(display);

        self.terminal.changed.notify_all();

        *self
            .size
            .lock()
            .map_err(|_| anyhow!("the session size is poisoned"))? = size;

        Ok(())
    }

    pub fn size(&self) -> Result<TerminalSize> {
        self.size
            .lock()
            .map(|size| *size)
            .map_err(|_| anyhow!("the session size is poisoned"))
    }

    pub fn scroll(&self, how: Scroll) -> Result<()> {
        let mut display = self.terminal.display()?;

        let before = display.term.grid().display_offset();

        display.term.scroll_display(scrolling(how));

        if display.term.grid().display_offset() != before {
            display.revision += 1;
            drop(display);

            self.terminal.changed.notify_all();
        }

        Ok(())
    }

    pub fn screen(&self, since: u64, wait: Duration) -> Result<Option<Screen>> {
        let display = self.terminal.display()?;
        let wakes = display.wakes;

        let (display, _) = self
            .terminal
            .changed
            .wait_timeout_while(display, wait, |display| {
                display.revision == since && display.wakes == wakes
            })
            .map_err(|_| anyhow!("the terminal state is poisoned"))?;

        if display.revision == since {
            return Ok(None);
        }

        Ok(Some(screen::capture(&display.term, display.revision)))
    }

    pub fn wake(&self) -> Result<()> {
        self.terminal.wake()
    }

    pub fn agent(&self) -> Result<Option<AgentState>> {
        self.agent
            .lock()
            .map(|state| *state)
            .map_err(|_| anyhow!("the agent state is poisoned"))
    }

    pub fn set_agent(&self, state: Option<AgentState>) -> Result<()> {
        *self
            .agent
            .lock()
            .map_err(|_| anyhow!("the agent state is poisoned"))? = state;

        Ok(())
    }

    pub fn exit_status(&self) -> Result<Option<ExitStatus>> {
        self.exit.peek()
    }

    pub fn wait(&self) -> Result<ExitStatus> {
        self.exit.wait()
    }

    pub fn kill(&self) -> Result<()> {
        let mut reaper = self
            .reaper
            .lock()
            .map_err(|_| anyhow!("the child killer is poisoned"))?;

        if reaper.reaped {
            return Ok(());
        }

        reaper
            .killer
            .kill()
            .context("could not signal the child process")
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.kill();
    }
}

impl SessionConfig {
    pub fn new(program: impl Into<String>, size: TerminalSize) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: None,
            env: vec![("TERM".to_string(), "xterm-256color".to_string())],
            size,
            scrollback: DEFAULT_SCROLLBACK,
        }
    }

    fn command(&self) -> CommandBuilder {
        let mut command = CommandBuilder::new(&self.program);
        command.args(&self.args);

        if let Some(cwd) = &self.cwd {
            command.cwd(cwd);
        }

        for (key, value) in &self.env {
            command.env(key, value);
        }

        command
    }
}

struct Grid(TerminalSize);

impl Dimensions for Grid {
    fn total_lines(&self) -> usize {
        self.0.rows as usize
    }

    fn screen_lines(&self) -> usize {
        self.0.rows as usize
    }

    fn columns(&self) -> usize {
        self.0.cols as usize
    }
}

fn scrolling(how: Scroll) -> Scrolling {
    match how {
        Scroll::Up(lines) => Scrolling::Delta(lines as i32),
        Scroll::Down(lines) => Scrolling::Delta(-(lines as i32)),
        Scroll::Bottom => Scrolling::Bottom,
    }
}

fn pty_size(size: TerminalSize) -> PtySize {
    PtySize {
        rows: size.rows,
        cols: size.cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

struct Terminal {
    display: Mutex<Display>,
    changed: Condvar,
}

impl Terminal {
    fn display(&self) -> Result<MutexGuard<'_, Display>> {
        self.display
            .lock()
            .map_err(|_| anyhow!("the terminal state is poisoned"))
    }

    fn wake(&self) -> Result<()> {
        self.display()?.wakes += 1;
        self.changed.notify_all();

        Ok(())
    }
}

struct Display {
    term: Term<VoidListener>,
    revision: u64,
    wakes: u64,
}

fn pump(
    mut reader: Box<dyn Read + Send>,
    mut child: Box<dyn Child + Send + Sync>,
    terminal: &Terminal,
    exit: &ExitSlot,
    reaper: &Mutex<Reaper>,
) {
    let mut parser: Processor<StdSyncHandler> = Processor::new();
    let mut buffer = [0u8; READ_BUFFER];

    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                let Ok(mut display) = terminal.display.lock() else {
                    break;
                };

                parser.advance(&mut display.term, &buffer[..read]);
                display.revision += 1;
                drop(display);

                terminal.changed.notify_all();
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }

    let _ = terminal.wake();

    if let Ok(mut reaper) = reaper.lock() {
        reaper.reaped = true;
    }

    let status = child.wait().map_err(|error| error.to_string());

    drop(reader);
    drop(child);

    exit.publish(status);
}

struct Reaper {
    killer: Box<dyn ChildKiller + Send + Sync>,
    reaped: bool,
}

#[derive(Default)]
struct ExitSlot {
    status: Mutex<Option<Result<ExitStatus, String>>>,
    settled: Condvar,
}

impl ExitSlot {
    fn publish(&self, status: Result<ExitStatus, String>) {
        if let Ok(mut slot) = self.status.lock() {
            *slot = Some(status);
        }

        self.settled.notify_all();
    }

    fn peek(&self) -> Result<Option<ExitStatus>> {
        let slot = self
            .status
            .lock()
            .map_err(|_| anyhow!("the exit status is poisoned"))?;

        match slot.as_ref() {
            None => Ok(None),
            Some(Ok(status)) => Ok(Some(status.clone())),
            Some(Err(error)) => Err(anyhow!("could not reap the child process: {error}")),
        }
    }

    fn wait(&self) -> Result<ExitStatus> {
        let mut slot = self
            .status
            .lock()
            .map_err(|_| anyhow!("the exit status is poisoned"))?;

        while slot.is_none() {
            slot = self
                .settled
                .wait(slot)
                .map_err(|_| anyhow!("the exit status is poisoned"))?;
        }

        match slot.as_ref() {
            Some(Ok(status)) => Ok(status.clone()),
            Some(Err(error)) => Err(anyhow!("could not reap the child process: {error}")),
            None => unreachable!("the loop above only exits once the slot is filled"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use muxlo_protocol::screen::{Color, Cursor};

    use super::*;

    const SMALL: TerminalSize = TerminalSize { rows: 6, cols: 20 };

    #[test]
    fn output_reaches_the_screen() {
        let session = run("printf 'hello from the shell'", SMALL);
        session.wait().expect("the shell should exit");

        assert_eq!(row(&session, 0), "hello from the shell");
    }

    #[test]
    fn exit_status_is_reported() {
        let session = run("exit 3", SMALL);

        let status = session.wait().expect("the shell should exit");

        assert_eq!(status.exit_code(), 3);
        assert_eq!(
            session
                .exit_status()
                .expect("the status should be readable")
                .map(|s| s.exit_code()),
            Some(3)
        );
    }

    #[test]
    fn input_reaches_the_child() {
        let session = run("read line; printf 'got:%s' \"$line\"", SMALL);

        session
            .write_input(b"muxlo\n")
            .expect("the child should accept input");
        session.wait().expect("the shell should exit");

        let screen: Vec<String> = (0..3).map(|line| row(&session, line)).collect();

        assert!(
            screen.iter().any(|line| line == "got:muxlo"),
            "screen was {screen:?}"
        );
    }

    #[test]
    fn growing_the_terminal_rejoins_a_wrapped_line() {
        let session = run("printf 'the quick brown fox jumps'", SMALL);
        session.wait().expect("the shell should exit");

        assert_eq!(row(&session, 0), "the quick brown fox");

        session
            .resize(TerminalSize { rows: 6, cols: 40 })
            .expect("the resize should work");

        assert_eq!(row(&session, 0), "the quick brown fox jumps");
        assert_eq!(
            session.size().expect("the size should be readable").cols,
            40
        );
    }

    #[test]
    fn wide_characters_take_two_cells() {
        let session = run("printf 'ab\\355\\225\\234c'", SMALL);
        session.wait().expect("the shell should exit");

        let snapshot = snapshot(&session);
        let cells: Vec<char> = snapshot.row(0)[..5].iter().map(|cell| cell.ch).collect();

        assert_eq!(cells, vec!['a', 'b', '\u{d55c}', ' ', 'c']);
    }

    #[test]
    fn colors_and_attributes_reach_the_snapshot() {
        let session = run("printf '\\033[1;31mred\\033[0m.'", SMALL);
        session.wait().expect("the shell should exit");

        let snapshot = snapshot(&session);
        let colored = snapshot.row(0)[0];
        let plain = snapshot.row(0)[3];

        assert_eq!(colored.ch, 'r');
        assert_eq!(colored.fg, Color::Indexed(1));
        assert!(colored.style.bold);

        assert_eq!(plain.fg, Color::Default);
        assert!(!plain.style.bold);
    }

    #[test]
    fn the_snapshot_reports_where_the_cursor_sits() {
        let session = run("printf 'hi'", SMALL);
        session.wait().expect("the shell should exit");

        let snapshot = snapshot(&session);

        assert_eq!(snapshot.cursor, Some(Cursor { row: 0, col: 2 }));
    }

    #[test]
    fn a_screen_request_waits_until_the_child_prints() {
        let session = run("sleep 0.2; printf 'late'", SMALL);
        let revision = snapshot(&session).revision;

        let screen = session
            .screen(revision, Duration::from_secs(2))
            .expect("the screen should be readable");

        assert!(
            screen.is_some(),
            "the request gave up before anything moved"
        );
    }

    #[test]
    fn waking_a_session_releases_a_request_waiting_on_it() {
        let session = Arc::new(run("exec sleep 30", SMALL));
        let revision = snapshot(&session).revision;

        thread::spawn({
            let session = Arc::clone(&session);

            move || {
                thread::sleep(Duration::from_millis(50));
                session.wake().expect("the session should wake");
            }
        });

        let started = Instant::now();
        let screen = session
            .screen(revision, Duration::from_secs(10))
            .expect("the screen should be readable");

        assert!(screen.is_none());
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the wake did not release the request"
        );
    }

    #[test]
    fn killing_a_session_that_already_exited_signals_nothing() {
        let session = run("exit 0", SMALL);
        session.wait().expect("the shell should exit");

        session
            .kill()
            .expect("a reaped child must not be signalled again");
    }

    #[test]
    fn the_registry_hands_out_distinct_ids() {
        let mut manager = Manager::new();

        let first = manager
            .spawn("test".to_string(), script("printf first"))
            .expect("the shell should start");
        let second = manager
            .spawn("test".to_string(), script("printf second"))
            .expect("the shell should start");

        assert_ne!(first, second);
        assert_eq!(manager.ids(), vec![first, second]);

        for id in manager.ids() {
            manager
                .get(id)
                .expect("the session should be there")
                .wait()
                .expect("it should exit");
        }

        assert_eq!(
            row(manager.get(first).expect("the session should be there"), 0),
            "first"
        );
        assert_eq!(
            row(manager.get(second).expect("the session should be there"), 0),
            "second"
        );
    }

    #[test]
    fn removing_a_session_takes_it_out_of_the_registry() {
        let mut manager = Manager::new();
        let id = manager
            .spawn("test".to_string(), script("exec sleep 30"))
            .expect("the shell should start");

        let session = manager
            .remove(id)
            .expect("the session should be handed back");

        assert!(manager.get(id).is_none());
        assert!(manager.ids().is_empty());

        session.kill().expect("the child should take the signal");
        assert!(!session.wait().expect("the shell should exit").success());
    }

    fn run(source: &str, size: TerminalSize) -> Session {
        Session::spawn("test".to_string(), script_with_size(source, size))
            .expect("the shell should start")
    }

    fn script(source: &str) -> SessionConfig {
        script_with_size(source, SMALL)
    }

    fn script_with_size(source: &str, size: TerminalSize) -> SessionConfig {
        let mut config = SessionConfig::new("sh", size);
        config.args = vec!["-c".to_string(), source.to_string()];

        config
    }

    fn snapshot(session: &Session) -> Screen {
        session
            .screen(0, Duration::ZERO)
            .expect("the screen should be readable")
            .expect("revision 0 is never current")
    }

    fn row(session: &Session, line: u16) -> String {
        session
            .screen(0, Duration::ZERO)
            .expect("the screen should be readable")
            .expect("revision 0 is never current")
            .text(line)
    }
}
