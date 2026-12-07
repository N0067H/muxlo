use std::io::{ErrorKind, Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
use anyhow::{Context, Result, anyhow};
use portable_pty::{
    Child, ChildKiller, CommandBuilder, ExitStatus, MasterPty, PtySize, native_pty_system,
};

pub const DEFAULT_SCROLLBACK: usize = 10_000;

const READ_BUFFER: usize = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalSize {
    pub rows: u16,
    pub cols: u16,
}

#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub size: TerminalSize,
    pub scrollback: usize,
}

pub struct Session {
    master: Box<dyn MasterPty + Send>,
    writer: Mutex<Box<dyn Write + Send>>,
    terminal: Arc<Mutex<Term<VoidListener>>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    exit: Arc<ExitSlot>,
    size: Mutex<TerminalSize>,
}

impl Session {
    pub fn spawn(config: SessionConfig) -> Result<Self> {
        let pair = native_pty_system()
            .openpty(config.size.into())
            .context("could not open a pty")?;

        let child = pair
            .slave
            .spawn_command(config.command())
            .with_context(|| format!("could not start {}", config.program))?;

        drop(pair.slave);

        let killer = child.clone_killer();
        let reader = pair
            .master
            .try_clone_reader()
            .context("could not read from the pty")?;
        let writer = pair
            .master
            .take_writer()
            .context("could not write to the pty")?;

        let terminal = Arc::new(Mutex::new(Term::new(
            Config {
                scrolling_history: config.scrollback,
                ..Config::default()
            },
            &config.size,
            VoidListener,
        )));
        let exit = Arc::new(ExitSlot::default());

        thread::Builder::new()
            .name(format!("muxlo-pty-{}", config.program))
            .spawn({
                let terminal = Arc::clone(&terminal);
                let exit = Arc::clone(&exit);
                move || pump(reader, child, &terminal, &exit)
            })
            .context("could not start the pty reader thread")?;

        Ok(Self {
            master: pair.master,
            writer: Mutex::new(writer),
            terminal,
            killer: Mutex::new(killer),
            exit,
            size: Mutex::new(config.size),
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
            .resize(size.into())
            .context("could not resize the pty")?;

        self.terminal
            .lock()
            .map_err(|_| anyhow!("the terminal state is poisoned"))?
            .resize(size);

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

    pub fn with_screen<R>(&self, read: impl FnOnce(&Term<VoidListener>) -> R) -> Result<R> {
        let terminal = self
            .terminal
            .lock()
            .map_err(|_| anyhow!("the terminal state is poisoned"))?;

        Ok(read(&terminal))
    }

    pub fn exit_status(&self) -> Result<Option<ExitStatus>> {
        self.exit.peek()
    }

    pub fn wait(&self) -> Result<ExitStatus> {
        self.exit.wait()
    }

    pub fn kill(&self) -> Result<()> {
        self.killer
            .lock()
            .map_err(|_| anyhow!("the child killer is poisoned"))?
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

impl Dimensions for TerminalSize {
    fn total_lines(&self) -> usize {
        self.rows as usize
    }

    fn screen_lines(&self) -> usize {
        self.rows as usize
    }

    fn columns(&self) -> usize {
        self.cols as usize
    }
}

impl From<TerminalSize> for PtySize {
    fn from(size: TerminalSize) -> Self {
        Self {
            rows: size.rows,
            cols: size.cols,
            pixel_width: 0,
            pixel_height: 0,
        }
    }
}

fn pump(
    mut reader: Box<dyn Read + Send>,
    mut child: Box<dyn Child + Send + Sync>,
    terminal: &Mutex<Term<VoidListener>>,
    exit: &ExitSlot,
) {
    let mut parser: Processor<StdSyncHandler> = Processor::new();
    let mut buffer = [0u8; READ_BUFFER];

    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                let Ok(mut terminal) = terminal.lock() else {
                    break;
                };

                parser.advance(&mut *terminal, &buffer[..read]);
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }

    let status = child.wait().map_err(|error| error.to_string());

    drop(reader);
    drop(child);

    exit.publish(status);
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
    use alacritty_terminal::index::{Column, Line};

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

        let cells = session
            .with_screen(|term| {
                let grid = term.grid();
                (0..5)
                    .map(|column| grid[Line(0)][Column(column)].c)
                    .collect::<Vec<_>>()
            })
            .expect("the screen should be readable");

        assert_eq!(cells, vec!['a', 'b', '\u{d55c}', ' ', 'c']);
    }

    fn run(script: &str, size: TerminalSize) -> Session {
        let mut config = SessionConfig::new("sh", size);
        config.args = vec!["-c".to_string(), script.to_string()];

        Session::spawn(config).expect("the shell should start")
    }

    fn row(session: &Session, line: i32) -> String {
        session
            .with_screen(|term| {
                let grid = term.grid();

                (0..grid.columns())
                    .map(|column| grid[Line(line)][Column(column)].c)
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .expect("the screen should be readable")
    }
}
