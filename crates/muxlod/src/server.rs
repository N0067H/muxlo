use std::fs;
use std::io::{BufReader, BufWriter};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

use anyhow::{Context, Result, anyhow, bail};
use muxlo_protocol::frame;
use muxlo_protocol::message::{Request, Response, SessionId, SessionInfo, Spawn, Status};
use muxlo_protocol::socket;

use crate::session::{Manager, Session, SessionConfig};

pub fn serve() -> Result<()> {
    let path = socket::prepare()?;
    let listener = bind(&path)?;

    let server = Arc::new(Server {
        manager: Mutex::new(Manager::new()),
        path: path.clone(),
        stopping: AtomicBool::new(false),
    });

    for stream in listener.incoming() {
        if server.stopping.load(Ordering::Relaxed) {
            break;
        }

        let stream = stream.context("could not accept a client")?;
        let server = Arc::clone(&server);

        thread::Builder::new()
            .name("muxlod-client".to_string())
            .spawn(move || server.talk(stream))
            .context("could not start a client thread")?;
    }

    let _ = fs::remove_file(&path);

    Ok(())
}

struct Server {
    manager: Mutex<Manager>,
    path: PathBuf,
    stopping: AtomicBool,
}

impl Server {
    fn talk(&self, stream: UnixStream) {
        let Ok(write_half) = stream.try_clone() else {
            return;
        };

        let mut reader = BufReader::new(stream);
        let mut writer = BufWriter::new(write_half);

        loop {
            let request = match frame::read::<_, Request>(&mut reader) {
                Ok(Some(request)) => request,
                Ok(None) => break,
                Err(_) => break,
            };

            let stop = matches!(request, Request::Shutdown);
            let response = self.answer(request);

            if frame::write(&mut writer, &response).is_err() {
                break;
            }

            if stop {
                self.stop();

                break;
            }
        }
    }

    fn answer(&self, request: Request) -> Response {
        match self.handle(request) {
            Ok(response) => response,
            Err(error) => Response::Failed(format!("{error:#}")),
        }
    }

    fn handle(&self, request: Request) -> Result<Response> {
        match request {
            Request::Hello { version } => self.greet(version),
            Request::Status => self.status(),
            Request::Shutdown => Ok(Response::Done),
            Request::Sessions => self.sessions(),
            Request::Spawn(spawn) => self.spawn(spawn),
            Request::Input { id, bytes } => {
                self.with(id, |session| session.write_input(&bytes))?;

                Ok(Response::Done)
            }
            Request::Resize { id, size } => {
                self.with(id, |session| session.resize(size))?;

                Ok(Response::Done)
            }
            Request::Screen { id, since, wait } => {
                let screen = self.with(id, |session| session.screen(since, wait))?;

                Ok(screen.map_or(Response::Unchanged, Response::Screen))
            }
            Request::Scroll { id, how } => {
                self.with(id, |session| session.scroll(how))?;

                Ok(Response::Done)
            }
            Request::Kill { id } => self.kill(id),
            Request::Agent { id, state } => {
                self.with(id, |session| session.set_agent(state))?;

                Ok(Response::Done)
            }
            Request::Wake { id } => {
                self.with(id, |session| session.wake())?;

                Ok(Response::Done)
            }
        }
    }

    fn greet(&self, version: u16) -> Result<Response> {
        if version != frame::VERSION {
            bail!(
                "this daemon speaks protocol {} and the client speaks {version}",
                frame::VERSION
            );
        }

        Ok(Response::Done)
    }

    fn status(&self) -> Result<Response> {
        Ok(Response::Status(Status {
            version: frame::VERSION,
            pid: process::id(),
            sessions: self.manager()?.ids().len(),
        }))
    }

    fn sessions(&self) -> Result<Response> {
        let manager = self.manager()?;

        let sessions = manager
            .ids()
            .into_iter()
            .filter_map(|id| manager.get(id).map(|session| (id, session)))
            .map(|(id, session)| SessionInfo {
                id,
                label: session.label.clone(),
                program: session.config.program.clone(),
                args: session.config.args.clone(),
                running: matches!(session.exit_status(), Ok(None)),
                agent: session.agent().unwrap_or(None),
            })
            .collect();

        Ok(Response::Sessions(sessions))
    }

    fn spawn(&self, spawn: Spawn) -> Result<Response> {
        let mut config = SessionConfig::new(&spawn.program, spawn.size);
        config.args = spawn.args;
        config.cwd = spawn.cwd;

        let id = self.manager()?.spawn(spawn.label, config)?;

        Ok(Response::Spawned(id))
    }

    fn kill(&self, id: SessionId) -> Result<Response> {
        let Some(session) = self.manager()?.remove(id) else {
            return Ok(Response::Done);
        };

        session.kill()?;
        session.wake()?;

        Ok(Response::Done)
    }

    fn with<R>(&self, id: SessionId, act: impl FnOnce(&Session) -> Result<R>) -> Result<R> {
        let session = self
            .manager()?
            .get(id)
            .cloned()
            .with_context(|| format!("there is no session {}", id.0))?;

        act(&session)
    }

    fn manager(&self) -> Result<MutexGuard<'_, Manager>> {
        self.manager
            .lock()
            .map_err(|_| anyhow!("the session registry is poisoned"))
    }

    fn stop(&self) {
        self.stopping.store(true, Ordering::Relaxed);

        let _ = UnixStream::connect(&self.path);
    }
}

fn bind(path: &Path) -> Result<UnixListener> {
    if path.exists() {
        if UnixStream::connect(path).is_ok() {
            bail!("a daemon is already listening on {}", path.display());
        }

        fs::remove_file(path)
            .with_context(|| format!("could not clear the stale socket {}", path.display()))?;
    }

    let listener = UnixListener::bind(path)
        .with_context(|| format!("could not listen on {}", path.display()))?;

    fs::set_permissions(path, fs::Permissions::from_mode(socket::SOCKET_MODE))
        .with_context(|| format!("could not lock down {}", path.display()))?;

    Ok(listener)
}
