use std::collections::HashSet;
use std::env;
use std::ffi::OsStr;
use std::io::stdout;
use std::panic;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use muxlo_protocol::message::{AgentState, Scroll, SessionId, SessionInfo, Spawn};
use muxlo_protocol::screen::{self, Encoding, Mouse, Screen, TerminalSize, Tracking};
use ratatui::DefaultTerminal;
use ratatui::Frame;
use ratatui::crossterm::event::{
    DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyModifiers, MouseButton,
    MouseEvent, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};

use crate::agent;
use crate::app::feed::{Feed, Signal, Watched};
use crate::app::hook::Hooks;
use crate::app::keymap::{Action, Choice, Keymap, Section};
use crate::app::prompt::Prompt;
use crate::client::Client;
use crate::git::Watcher;
use crate::project::{self, Project, Registry};

pub mod feed;
pub mod hook;
pub mod keymap;
pub mod layout;
pub mod prompt;

const SIDEBAR_WIDTH: u16 = 20;
const CHECK: Duration = Duration::from_millis(500);
const STARTUP_SIZE: TerminalSize = TerminalSize { rows: 24, cols: 80 };
const UNKNOWN_SIZE: TerminalSize = TerminalSize { rows: 0, cols: 0 };

const WHEEL_LINES: u16 = 3;

const INSERT_HINT: &str = "ctrl+g normal";
const COMPOSED_KEY: &str = "an input method sent that key - see hooks.toml";
const EMPTY_HINT: &str = "no tabs here - press space n to open one";
const PALETTE_HINT: &str = "enter run  esc cancel  up/down choose";

pub fn run(open: Option<PathBuf>) -> Result<()> {
    let mut app = App::new(open)?;

    release_mouse_on_panic();

    let mut terminal = ratatui::try_init().context("could not set up the terminal")?;
    let captured = execute!(stdout(), EnableMouseCapture).context("could not capture the mouse");

    let outcome = app.run(&mut terminal);

    let released = execute!(stdout(), DisableMouseCapture).context("could not release the mouse");
    let restored = ratatui::try_restore().context("could not restore the terminal");

    outcome.and(captured).and(released).and(restored)
}

fn release_mouse_on_panic() {
    let previous = panic::take_hook();

    panic::set_hook(Box::new(move |info| {
        let _ = execute!(stdout(), DisableMouseCapture);
        previous(info);
    }));
}

struct App {
    client: Client,
    keymap: Keymap,
    hooks: Hooks,
    git: Watcher,
    workspaces: Vec<Workspace>,
    active: usize,
    area: Rect,
    size: TerminalSize,
    screen: Option<Screen>,
    shown: Option<SessionId>,
    checked: Instant,
    mode: Mode,
    prompt: Prompt,
    palette: Palette,
    message: Option<String>,
    chrome: bool,
    dirty: bool,
    quit: bool,
}

struct Workspace {
    project: Project,
    pending: Option<Vec<project::Tab>>,
    tabs: Vec<Tab>,
    active: usize,
    previous: usize,
}

struct Tab {
    id: SessionId,
    title: String,
    size: TerminalSize,
    agent: Option<AgentState>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal(Option<Prefix>),
    Insert,
    Command,
    Palette,
}

#[derive(Debug, Default)]
struct Palette {
    filter: String,
    choice: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prefix {
    Goto,
    Space,
    Next,
    Previous,
}

impl App {
    fn new(open: Option<PathBuf>) -> Result<Self> {
        let registry = Registry::load()?;
        let mut saved = layout::Layout::load()?;

        let keymap = Keymap::load()?;
        let hooks = Hooks::load()?;
        let mut client = Client::connect_or_start()?;
        let live = client.sessions()?;

        let opening = match open {
            Some(path) => Project::open(&path)?,
            None => Project::here()?,
        };

        let workspaces: Vec<Workspace> = registry
            .projects()
            .iter()
            .cloned()
            .map(|project| {
                let restored = saved.take(&project.name);

                attach(&live, project, restored)
            })
            .collect();

        let git = Watcher::watch(
            workspaces
                .iter()
                .map(|workspace| workspace.project.path.clone())
                .collect(),
        );

        let mut app = Self {
            client,
            keymap,
            hooks,
            git,
            workspaces,
            active: 0,
            area: Rect::ZERO,
            size: STARTUP_SIZE,
            screen: None,
            shown: None,
            checked: Instant::now(),
            mode: Mode::Insert,
            prompt: Prompt::default(),
            palette: Palette::default(),
            message: None,
            chrome: true,
            dirty: true,
            quit: false,
        };

        let start = app.reveal(opening);
        app.enter(start);

        Ok(app)
    }

    fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        let outcome = Client::connect()
            .and_then(Feed::start)
            .and_then(|feed| self.event_loop(terminal, &feed));

        let restored = match self.mode {
            Mode::Insert => Ok(()),
            Mode::Normal(_) | Mode::Command | Mode::Palette => self.hooks.run(Mode::Insert),
        };

        let saved = saved_layout(&self.workspaces).save();

        outcome.and(restored).and(saved)
    }

    fn event_loop(&mut self, terminal: &mut DefaultTerminal, feed: &Feed) -> Result<()> {
        while !self.quit {
            terminal
                .autoresize()
                .context("could not read the terminal size")?;

            self.sync_size(terminal.get_frame().area())?;
            self.retarget(feed)?;

            if self.dirty {
                terminal
                    .draw(|frame| self.render(frame))
                    .context("could not draw the interface")?;

                self.dirty = false;
            }

            let signal = feed.next(CHECK.saturating_sub(self.checked.elapsed()))?;

            self.handle_signal(signal);
            self.close_exited()?;
        }

        Ok(())
    }

    fn sync_size(&mut self, area: Rect) -> Result<()> {
        self.area = area;

        let grid = panes(area, self.chrome).grid;

        if grid.width == 0 || grid.height == 0 {
            return Ok(());
        }

        let size = TerminalSize {
            rows: grid.height,
            cols: grid.width,
        };

        if size != self.size {
            self.size = size;
            self.dirty = true;
        }

        let stale: Vec<SessionId> = self
            .workspaces
            .iter()
            .flat_map(|workspace| &workspace.tabs)
            .filter(|tab| tab.size != self.size)
            .map(|tab| tab.id)
            .collect();

        for id in stale {
            self.client.resize(id, self.size)?;
            self.mark_resized(id);
        }

        Ok(())
    }

    fn mark_resized(&mut self, id: SessionId) {
        let size = self.size;

        for tab in self
            .workspaces
            .iter_mut()
            .flat_map(|workspace| &mut workspace.tabs)
            .filter(|tab| tab.id == id)
        {
            tab.size = size;
        }
    }

    fn retarget(&mut self, feed: &Feed) -> Result<()> {
        let id = self.active_id();

        if id == self.shown {
            return Ok(());
        }

        let previous = self.shown;

        self.shown = id;
        self.screen = match id {
            Some(id) => self.client.screen(id, 0, Duration::ZERO)?,
            None => None,
        };
        self.dirty = true;

        let since = self.screen.as_ref().map_or(0, |screen| screen.revision);

        feed.watch(id.map(|id| Watched { id, since }));

        if let Some(previous) = previous {
            let _ = self.client.wake(previous);
        }

        Ok(())
    }

    fn workspace(&self) -> &Workspace {
        &self.workspaces[self.active]
    }

    fn active_id(&self) -> Option<SessionId> {
        let workspace = self.workspace();

        workspace.tabs.get(workspace.active).map(|tab| tab.id)
    }
}

impl App {
    fn handle_signal(&mut self, signal: Option<Signal>) {
        match signal {
            Some(Signal::Terminal(Event::Key(key))) => {
                self.handle_key(key);
                self.dirty = true;
            }
            Some(Signal::Terminal(Event::Mouse(mouse))) => self.handle_mouse(mouse),
            Some(Signal::Terminal(Event::Resize(_, _))) => self.dirty = true,
            Some(Signal::Terminal(_)) => {}
            Some(Signal::Frame(id, screen)) if self.shown == Some(id) => {
                self.screen = Some(screen);
                self.dirty = true;
            }
            Some(Signal::Frame(_, _)) => {}
            Some(Signal::Ended) => self.quit = true,
            None => {}
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        self.message = None;

        if self.keymap.action(Section::Global, key) == Some(Action::ToggleMode) {
            self.change_mode(self.mode.toggled());
            self.prompt.clear();

            return;
        }

        let section = match self.mode {
            Mode::Insert => return self.send_key(key),
            Mode::Command => return self.edit_command(key),
            Mode::Palette => return self.edit_palette(key),
            Mode::Normal(None) => Section::Normal,
            Mode::Normal(Some(prefix)) => Section::from(prefix),
        };

        if section != Section::Normal {
            self.mode = Mode::Normal(None);
        }

        let Some(action) = self.keymap.action(section, key) else {
            if let KeyCode::Char(character) = key.code
                && !character.is_ascii()
            {
                self.message = Some(COMPOSED_KEY.to_string());
            }

            return;
        };

        self.act(action);
    }

    fn act(&mut self, action: Action) {
        let tabs = self.workspace().tabs.len();
        let projects = self.workspaces.len();

        match action {
            Action::ToggleMode => self.change_mode(self.mode.toggled()),
            Action::Insert => self.change_mode(Mode::Insert),
            Action::Command => self.mode = Mode::Command,
            Action::Palette => self.open_palette(),
            Action::Prefix(prefix) => self.mode = Mode::Normal(Some(prefix)),
            Action::NextTab => self.step_tab(1),
            Action::PreviousTab => self.step_tab(-1),
            Action::FirstTab => self.select_tab(0),
            Action::LastTab => self.select_tab(tabs.saturating_sub(1)),
            Action::LastUsedTab => self.select_tab(self.workspace().previous),
            Action::SelectTab(index) => self.select_tab(index),
            Action::NextProject => self.step_project(1),
            Action::PreviousProject => self.step_project(-1),
            Action::FirstProject => self.enter(0),
            Action::LastProject => self.enter(projects - 1),
            Action::NewTab => self.open_tab(&default_shell(), Vec::new()),
            Action::CloseTab => self.close_active_tab(),
            Action::ToggleChrome => {
                self.chrome = !self.chrome;
                self.dirty = true;
            }
            Action::ScrollUp => self.scroll(Scroll::Up(self.half())),
            Action::ScrollDown => self.scroll(Scroll::Down(self.half())),
            Action::ScrollBottom => self.scroll(Scroll::Bottom),
            Action::NextWaiting => self.jump_to_waiting(1),
            Action::PreviousWaiting => self.jump_to_waiting(-1),
            Action::Quit => self.quit = true,
        }
    }

    fn send_key(&mut self, key: KeyEvent) {
        let app_cursor_keys = self
            .screen
            .as_ref()
            .is_some_and(|screen| screen.app_cursor_keys);

        let Some(bytes) = encode(key, app_cursor_keys) else {
            return;
        };

        let Some(id) = self.active_id() else {
            return;
        };

        self.message = self.client.input(id, bytes).err().map(format_error);
    }

    fn handle_mouse(&mut self, event: MouseEvent) {
        let grid = panes(self.area, self.chrome).grid;

        if !grid.contains(Position::new(event.column, event.row)) {
            return;
        }

        let mouse = self
            .screen
            .as_ref()
            .map_or(Mouse::Off, |screen| screen.mouse);

        if let Mouse::On { tracking, encoding } = mouse {
            if let Some(bytes) = encode_mouse(event, tracking, encoding, grid) {
                self.send_mouse(bytes);
            }

            return;
        }

        let how = match event.kind {
            MouseEventKind::ScrollUp => Scroll::Up(WHEEL_LINES),
            MouseEventKind::ScrollDown => Scroll::Down(WHEEL_LINES),
            _ => return,
        };

        self.scroll(how);
        self.dirty = true;
    }

    fn send_mouse(&mut self, bytes: Vec<u8>) {
        let Some(id) = self.active_id() else {
            return;
        };

        self.message = self.client.input(id, bytes).err().map(format_error);
        self.dirty = true;
    }

    fn jump_to_waiting(&mut self, step: isize) {
        match attention(&self.workspaces, self.active, step) {
            Some((workspace, tab)) => {
                self.enter(workspace);
                self.select_tab(tab);
            }
            None => self.message = Some("no agent is waiting".to_string()),
        }
    }

    fn open_palette(&mut self) {
        self.palette = Palette::default();
        self.mode = Mode::Palette;
    }

    fn edit_palette(&mut self, key: KeyEvent) {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let choices = self.choices();

        match key.code {
            KeyCode::Esc => self.mode = Mode::Normal(None),
            KeyCode::Enter => {
                let chosen = choices.get(self.palette.choice).map(|choice| choice.action);
                self.mode = Mode::Normal(None);

                if let Some(action) = chosen {
                    self.act(action);
                }
            }
            KeyCode::Backspace => {
                self.palette.filter.pop();
                self.palette.choice = 0;
            }
            KeyCode::Up => self.palette.choice = self.palette.choice.saturating_sub(1),
            KeyCode::Char('p') if control => {
                self.palette.choice = self.palette.choice.saturating_sub(1);
            }
            KeyCode::Down => self.step_choice(choices.len()),
            KeyCode::Char('n') if control => self.step_choice(choices.len()),
            KeyCode::Char(character) if !control => {
                self.palette.filter.push(character);
                self.palette.choice = 0;
            }
            _ => {}
        }
    }

    fn step_choice(&mut self, choices: usize) {
        self.palette.choice = (self.palette.choice + 1).min(choices.saturating_sub(1));
    }

    fn choices(&self) -> Vec<Choice> {
        matching(self.keymap.palette(), &self.palette.filter)
    }

    fn edit_command(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.prompt.clear();
                self.mode = Mode::Normal(None);
            }
            KeyCode::Enter => {
                let line = self.prompt.submit();
                self.mode = Mode::Normal(None);
                self.run_command(&line);
            }
            KeyCode::Tab => {
                let names = self.project_names();

                self.prompt.complete(&names);
            }
            KeyCode::Up => self.prompt.recall(-1),
            KeyCode::Down => self.prompt.recall(1),
            KeyCode::Backspace => self.prompt.pop(),
            KeyCode::Char(character) => self.prompt.push(character),
            _ => {}
        }
    }

    fn project_names(&self) -> Vec<String> {
        self.workspaces
            .iter()
            .map(|workspace| workspace.project.name.clone())
            .collect()
    }

    fn run_command(&mut self, line: &str) {
        let mut words = line.split_whitespace();

        let Some(word) = words.next() else {
            return;
        };

        let command = match prompt::resolve(word) {
            Ok(command) => command,
            Err(error) => {
                self.message = Some(format_error(error));

                return;
            }
        };

        match command {
            "new" => {
                let program = words.next().map_or_else(default_shell, str::to_string);
                let args = words.map(str::to_string).collect();

                self.open_tab(&program, args);
            }
            "close" => self.close_active_tab(),
            "open" => match words.next() {
                Some(path) => self.open_path(Path::new(path)),
                None => self.message = Some("open needs a path".to_string()),
            },
            "add" => self.keep_project(),
            "project" => match words.next() {
                Some(name) => self.open_project(name),
                None => self.message = Some("project needs a name".to_string()),
            },
            "quit" => self.quit = true,
            _ => {}
        }
    }
}

impl App {
    fn enter(&mut self, index: usize) {
        self.active = index;

        if let Some(pending) = self.workspaces[index].pending.take() {
            let restored = self.workspaces[index].active;

            if pending.is_empty() {
                self.open_tab(&default_shell(), Vec::new());
            } else {
                for tab in pending {
                    self.open_tab(&tab.program, tab.args);
                }
            }

            let workspace = &mut self.workspaces[index];
            workspace.active = restored.min(workspace.tabs.len().saturating_sub(1));
            workspace.previous = workspace.active;
        }

        if self.workspaces[index].tabs.is_empty() {
            self.mode = Mode::Normal(None);
        }
    }

    fn open_project(&mut self, name: &str) {
        match position(&self.workspaces, name) {
            Some(index) => self.enter(index),
            None => self.message = Some(format!("no project named {name}")),
        }
    }

    fn change_mode(&mut self, mode: Mode) {
        self.mode = mode;

        if mode == Mode::Insert {
            self.scroll(Scroll::Bottom);
        }

        if let Err(error) = self.hooks.run(mode) {
            self.message = Some(format_error(error));
        }
    }

    fn scroll(&mut self, how: Scroll) {
        let Some(id) = self.active_id() else {
            return;
        };

        if let Err(error) = self.client.scroll(id, how) {
            self.message = Some(format_error(error));
        }
    }

    fn half(&self) -> u16 {
        (self.size.rows / 2).max(1)
    }

    fn open_path(&mut self, path: &Path) {
        match Project::open(path) {
            Ok(project) => {
                let index = self.reveal(project);

                self.enter(index);
            }
            Err(error) => self.message = Some(format_error(error)),
        }
    }

    fn reveal(&mut self, project: Project) -> usize {
        if let Some(index) = self
            .workspaces
            .iter()
            .position(|workspace| workspace.project.path == project.path)
        {
            return index;
        }

        let mut project = project;
        project.name = free_name(&self.workspaces, &project.name);

        let live = self.client.sessions().unwrap_or_default();
        let workspace = attach(&live, project, None);

        self.git.add(workspace.project.path.clone());
        self.workspaces.push(workspace);

        self.workspaces.len() - 1
    }

    fn keep_project(&mut self) {
        self.message = Some(match self.keep() {
            Ok(name) => format!("{name} is in the project list"),
            Err(error) => format_error(error),
        });
    }

    fn keep(&mut self) -> Result<String> {
        let mut registry = Registry::load()?;
        let added = registry.register(self.workspace().project.clone())?;

        registry.save()?;

        Ok(added.name)
    }

    fn step_project(&mut self, step: isize) {
        self.enter(wrap(self.active, step, self.workspaces.len()));
    }

    fn open_tab(&mut self, program: &str, args: Vec<String>) {
        self.message = self.spawn_tab(program, args).err().map(format_error);
    }

    fn spawn_tab(&mut self, program: &str, args: Vec<String>) -> Result<()> {
        let project = &self.workspace().project;

        let spawn = Spawn {
            label: project.name.clone(),
            program: program.to_string(),
            args: args.clone(),
            cwd: Some(project.path.clone()),
            size: self.size,
        };

        let id = self.client.spawn(spawn)?;

        let size = self.size;
        let workspace = &mut self.workspaces[self.active];
        workspace.tabs.push(Tab {
            id,
            title: title(program),
            size,
            agent: None,
        });

        let last = workspace.tabs.len() - 1;
        self.select_tab(last);

        Ok(())
    }

    fn close_active_tab(&mut self) {
        let workspace = self.active;

        self.close_tab(workspace, self.workspaces[workspace].active);
    }

    fn close_tab(&mut self, workspace: usize, index: usize) {
        let tab = self.workspaces[workspace].close(index);
        self.message = self.client.kill(tab.id).err().map(format_error);

        if workspace == self.active && self.workspaces[workspace].tabs.is_empty() {
            self.mode = Mode::Normal(None);
        }
    }

    fn close_exited(&mut self) -> Result<()> {
        if self.checked.elapsed() < CHECK {
            return Ok(());
        }

        self.checked = Instant::now();
        self.dirty = true;

        let live = self.client.sessions()?;

        for tab in self
            .workspaces
            .iter_mut()
            .flat_map(|workspace| &mut workspace.tabs)
        {
            if let Some(session) = live.iter().find(|session| session.id == tab.id) {
                tab.agent = session.agent;
            }
        }

        let running: HashSet<SessionId> = live
            .into_iter()
            .filter(|session| session.running)
            .map(|session| session.id)
            .collect();

        let exited: Vec<(usize, usize)> = self
            .workspaces
            .iter()
            .enumerate()
            .flat_map(|(workspace, open)| {
                open.tabs
                    .iter()
                    .enumerate()
                    .filter(|(_, tab)| !running.contains(&tab.id))
                    .map(move |(index, _)| (workspace, index))
            })
            .collect();

        for (workspace, index) in exited.into_iter().rev() {
            self.close_tab(workspace, index);
        }

        Ok(())
    }

    fn select_tab(&mut self, index: usize) {
        self.workspaces[self.active].select(index);
    }

    fn step_tab(&mut self, step: isize) {
        self.workspaces[self.active].step(step);
    }
}

impl App {
    fn render(&self, frame: &mut Frame) {
        let panes = panes(frame.area(), self.chrome);

        self.render_grid(frame, panes.grid);

        if self.chrome {
            self.render_sidebar(frame, panes.sidebar);
            self.render_status(frame, panes.status);
        }

        if self.mode == Mode::Palette {
            self.render_palette(frame, panes.grid);
        }
    }

    fn render_sidebar(&self, frame: &mut Frame, area: Rect) {
        let block = Block::new().borders(Borders::RIGHT);
        let inner = block.inner(area);

        frame.render_widget(block, area);

        let mut lines = vec![section("PROJECTS")];

        for (index, workspace) in self.workspaces.iter().enumerate() {
            let dirty = self
                .git
                .status(&workspace.project.path)
                .is_some_and(|status| status.dirty);

            let label = match dirty {
                true => format!("{} *", workspace.project.name),
                false => workspace.project.name.clone(),
            };

            lines.push(entry(&label, index == self.active));
        }

        lines.push(Line::raw(""));
        lines.push(section("TABS"));

        let workspace = self.workspace();

        for (index, tab) in workspace.tabs.iter().enumerate() {
            let label = format!("{} {}", index + 1, tab.title);

            lines.push(tab_entry(&label, index == workspace.active, tab.agent));
        }

        frame.render_widget(Paragraph::new(lines), inner);
    }

    fn render_grid(&self, frame: &mut Frame, area: Rect) {
        let Some(screen) = &self.screen else {
            let hint = Paragraph::new(EMPTY_HINT).style(Style::new().add_modifier(Modifier::DIM));

            frame.render_widget(hint, area);

            return;
        };

        let rows = area.height.min(screen.size.rows) as usize;
        let cols = area.width.min(screen.size.cols) as usize;
        let buffer = frame.buffer_mut();

        for (y, row) in screen.rows().take(rows).enumerate() {
            for (x, cell) in row.iter().take(cols).enumerate() {
                let position = (area.x + x as u16, area.y + y as u16);

                if let Some(target) = buffer.cell_mut(position) {
                    target.set_char(cell.ch).set_style(cell_style(cell));
                }
            }
        }

        if self.mode != Mode::Insert {
            return;
        }

        if let Some(cursor) = screen.cursor
            && (cursor.row as usize) < rows
            && (cursor.col as usize) < cols
        {
            frame.set_cursor_position(Position::new(area.x + cursor.col, area.y + cursor.row));
        }
    }

    fn hint(&self) -> String {
        match self.mode {
            Mode::Insert => INSERT_HINT.to_string(),
            Mode::Palette => PALETTE_HINT.to_string(),
            Mode::Normal(None) | Mode::Command => self.keymap.hint(Section::Normal),
            Mode::Normal(Some(prefix)) => self.keymap.hint(Section::from(prefix)),
        }
    }

    fn render_palette(&self, frame: &mut Frame, area: Rect) {
        let block = Block::bordered().title(format!(" > {} ", self.palette.filter));
        let inner = block.inner(area);

        frame.render_widget(Clear, area);
        frame.render_widget(block, area);

        let choices = self.choices();
        let rows = inner.height as usize;

        if choices.is_empty() || rows == 0 {
            let empty = Paragraph::new("nothing matches").style(dim());

            frame.render_widget(empty, inner);

            return;
        }

        let width = choices
            .iter()
            .map(|choice| choice.keys.chars().count())
            .max()
            .unwrap_or(0);

        let first = self.palette.choice.saturating_sub(rows.saturating_sub(1));

        let lines: Vec<Line> = choices
            .iter()
            .enumerate()
            .skip(first)
            .take(rows)
            .map(|(index, choice)| {
                let text = format!(" {:width$}  {}", choice.keys, choice.label);

                match index == self.palette.choice {
                    true => Line::styled(text, Style::new().add_modifier(Modifier::REVERSED)),
                    false => Line::raw(text),
                }
            })
            .collect();

        frame.render_widget(Paragraph::new(lines), inner);
        frame.set_cursor_position(Position::new(
            area.x + 4 + self.palette.filter.chars().count() as u16,
            area.y,
        ));
    }

    fn render_status(&self, frame: &mut Frame, area: Rect) {
        let badge = badge(self.mode);

        if self.mode == Mode::Command {
            let typed = format!(" :{}", self.prompt.text());
            let column = area.x + (badge.width() + typed.chars().count()) as u16;

            let mut spans = vec![badge, Span::raw(typed)];

            if let Some(offered) = offered(self.prompt.candidates()) {
                spans.push(Span::styled(offered, Style::default().fg(Color::DarkGray)));
            }

            frame.render_widget(Paragraph::new(Line::from(spans)), area);
            frame.set_cursor_position(Position::new(
                column.min(area.right().saturating_sub(1)),
                area.y,
            ));

            return;
        }

        let workspace = self.workspace();

        let head = self
            .git
            .status(&workspace.project.path)
            .map_or_else(String::new, |status| format!(" {}", status.head));

        let scrolled = match self.screen.as_ref().map_or(0, |screen| screen.offset) {
            0 => String::new(),
            lines => format!(" -{lines}"),
        };

        let position = match workspace.tabs.get(workspace.active) {
            Some(tab) => format!(
                " {}{head}  {}/{} {}{}{scrolled}  ",
                workspace.project.name,
                workspace.active + 1,
                workspace.tabs.len(),
                tab.title,
                tab.agent
                    .map_or_else(String::new, |state| format!(" [{}]", agent::name(state)))
            ),
            None => format!(" {}{head}  no tabs  ", workspace.project.name),
        };

        let trailing = self.message.clone().unwrap_or_else(|| self.hint());

        let line = Line::from(vec![
            badge,
            Span::raw(position),
            Span::styled(trailing, Style::new().add_modifier(Modifier::DIM)),
        ]);

        frame.render_widget(Paragraph::new(line), area);
    }
}

impl Workspace {
    fn select(&mut self, index: usize) {
        if index >= self.tabs.len() || index == self.active {
            return;
        }

        self.previous = self.active;
        self.active = index;
    }

    fn step(&mut self, step: isize) {
        if self.tabs.is_empty() {
            return;
        }

        self.select(wrap(self.active, step, self.tabs.len()));
    }

    fn close(&mut self, index: usize) -> Tab {
        let tab = self.tabs.remove(index);

        if self.tabs.is_empty() {
            self.active = 0;
            self.previous = 0;

            return tab;
        }

        self.active = shift(self.active, index);
        self.previous = shift(self.previous, index);

        tab
    }
}

impl Tab {
    fn attach(session: &SessionInfo) -> Self {
        Self {
            id: session.id,
            title: title(&session.program),
            size: UNKNOWN_SIZE,
            agent: session.agent,
        }
    }
}

impl Mode {
    fn toggled(self) -> Self {
        match self {
            Mode::Insert => Mode::Normal(None),
            Mode::Normal(_) | Mode::Command | Mode::Palette => Mode::Insert,
        }
    }

    fn label(self) -> (&'static str, Color) {
        match self {
            Mode::Normal(_) | Mode::Command | Mode::Palette => ("NOR", Color::Cyan),
            Mode::Insert => ("INS", Color::Green),
        }
    }
}

struct Panes {
    sidebar: Rect,
    grid: Rect,
    status: Rect,
}

fn panes(area: Rect, chrome: bool) -> Panes {
    if !chrome {
        return Panes {
            sidebar: Rect::ZERO,
            grid: area,
            status: Rect::ZERO,
        };
    }

    let [body, status] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(area);
    let [sidebar, grid] =
        Layout::horizontal([Constraint::Length(SIDEBAR_WIDTH), Constraint::Min(1)]).areas(body);

    Panes {
        sidebar,
        grid,
        status,
    }
}

fn badge(mode: Mode) -> Span<'static> {
    let (label, accent) = mode.label();

    Span::styled(
        format!(" {label} "),
        Style::new().fg(Color::Black).bg(accent),
    )
}

fn section(title: &str) -> Line<'static> {
    Line::styled(
        title.to_string(),
        Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
    )
}

fn tab_entry(label: &str, active: bool, agent: Option<AgentState>) -> Line<'static> {
    let mut line = entry(label, active);

    if let Some(state) = agent {
        let (glyph, colour) = badge_of(state);

        line.push_span(Span::styled(format!(" {glyph}"), Style::new().fg(colour)));
    }

    line
}

fn matching(choices: Vec<Choice>, filter: &str) -> Vec<Choice> {
    let wanted = filter.to_lowercase();

    choices
        .into_iter()
        .filter(|choice| choice.label.to_lowercase().contains(&wanted))
        .collect()
}

fn dim() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}

fn badge_of(state: AgentState) -> (char, Color) {
    match state {
        AgentState::Working => ('~', Color::Blue),
        AgentState::Waiting => ('!', Color::Yellow),
        AgentState::Done => ('+', Color::Green),
        AgentState::Failed => ('x', Color::Red),
    }
}

fn wants_attention(state: Option<AgentState>) -> bool {
    matches!(state, Some(AgentState::Waiting | AgentState::Done))
}

fn attention(workspaces: &[Workspace], from: usize, step: isize) -> Option<(usize, usize)> {
    let places: Vec<(usize, usize)> = workspaces
        .iter()
        .enumerate()
        .flat_map(|(workspace, open)| {
            open.tabs
                .iter()
                .enumerate()
                .filter(|(_, tab)| wants_attention(tab.agent))
                .map(move |(tab, _)| (workspace, tab))
        })
        .collect();

    if places.is_empty() {
        return None;
    }

    let here = (from, workspaces[from].active);

    let index = if step > 0 {
        places.iter().position(|place| *place > here).unwrap_or(0)
    } else {
        places
            .iter()
            .rposition(|place| *place < here)
            .unwrap_or(places.len() - 1)
    };

    Some(places[index])
}

fn entry(label: &str, active: bool) -> Line<'static> {
    let marker = if active { '>' } else { ' ' };
    let style = if active {
        Style::new().add_modifier(Modifier::BOLD)
    } else {
        Style::new().add_modifier(Modifier::DIM)
    };

    Line::styled(format!("{marker} {label}"), style)
}

fn attach(
    live: &[SessionInfo],
    project: Project,
    restored: Option<layout::Workspace>,
) -> Workspace {
    let tabs: Vec<Tab> = live
        .iter()
        .filter(|session| session.label == project.name)
        .map(Tab::attach)
        .collect();

    let wanted = restored.map_or(0, |workspace| workspace.active);
    let active = wanted.min(tabs.len().saturating_sub(1));
    let preset = tabs.is_empty().then(|| project.tabs.clone());

    Workspace {
        pending: preset,
        project,
        tabs,
        active,
        previous: active,
    }
}

fn offered(candidates: &[String]) -> Option<String> {
    if candidates.len() < 2 {
        return None;
    }

    Some(format!("   {}", candidates.join("  ")))
}

fn free_name(workspaces: &[Workspace], name: &str) -> String {
    if position(workspaces, name).is_none() {
        return name.to_string();
    }

    let mut suffix = 2;

    loop {
        let candidate = format!("{name}-{suffix}");

        if position(workspaces, &candidate).is_none() {
            return candidate;
        }

        suffix += 1;
    }
}

fn position(workspaces: &[Workspace], name: &str) -> Option<usize> {
    workspaces
        .iter()
        .position(|workspace| workspace.project.name == name)
}

fn saved_layout(workspaces: &[Workspace]) -> layout::Layout {
    let saved = workspaces
        .iter()
        .map(|workspace| layout::Workspace {
            project: workspace.project.name.clone(),
            active: workspace.active,
        })
        .collect();

    layout::Layout { workspaces: saved }
}

fn shift(position: usize, removed: usize) -> usize {
    if position >= removed && position > 0 {
        position - 1
    } else {
        position
    }
}

fn wrap(current: usize, step: isize, length: usize) -> usize {
    let length = length as isize;
    let next = (current as isize + step).rem_euclid(length);

    next as usize
}

fn cell_style(cell: &screen::Cell) -> Style {
    let mut modifier = Modifier::empty();

    modifier.set(Modifier::BOLD, cell.style.bold);
    modifier.set(Modifier::DIM, cell.style.dim);
    modifier.set(Modifier::ITALIC, cell.style.italic);
    modifier.set(Modifier::UNDERLINED, cell.style.underline);
    modifier.set(Modifier::REVERSED, cell.style.inverse);
    modifier.set(Modifier::CROSSED_OUT, cell.style.strikeout);

    Style::new()
        .fg(color(cell.fg))
        .bg(color(cell.bg))
        .add_modifier(modifier)
}

fn color(source: screen::Color) -> Color {
    match source {
        screen::Color::Default => Color::Reset,
        screen::Color::Indexed(index) => Color::Indexed(index),
        screen::Color::Rgb(red, green, blue) => Color::Rgb(red, green, blue),
    }
}

fn encode(key: KeyEvent, app_cursor_keys: bool) -> Option<Vec<u8>> {
    let control = key.modifiers.contains(KeyModifiers::CONTROL);

    let mut bytes = match key.code {
        KeyCode::Char(character) if control => vec![control_byte(character)?],
        KeyCode::Char(character) => character.to_string().into_bytes(),
        KeyCode::Enter => vec![b'\r'],
        KeyCode::Tab => vec![b'\t'],
        KeyCode::BackTab => b"\x1b[Z".to_vec(),
        KeyCode::Backspace => vec![0x7f],
        KeyCode::Esc => vec![0x1b],
        KeyCode::Up => cursor_key(b'A', app_cursor_keys),
        KeyCode::Down => cursor_key(b'B', app_cursor_keys),
        KeyCode::Right => cursor_key(b'C', app_cursor_keys),
        KeyCode::Left => cursor_key(b'D', app_cursor_keys),
        KeyCode::Home => cursor_key(b'H', app_cursor_keys),
        KeyCode::End => cursor_key(b'F', app_cursor_keys),
        KeyCode::Insert => b"\x1b[2~".to_vec(),
        KeyCode::Delete => b"\x1b[3~".to_vec(),
        KeyCode::PageUp => b"\x1b[5~".to_vec(),
        KeyCode::PageDown => b"\x1b[6~".to_vec(),
        KeyCode::F(number) => function_key(number)?,
        _ => return None,
    };

    if key.modifiers.contains(KeyModifiers::ALT) {
        bytes.insert(0, 0x1b);
    }

    Some(bytes)
}

fn control_byte(character: char) -> Option<u8> {
    match character {
        ' ' => Some(0x00),
        '?' => Some(0x7f),
        '@'..='_' => Some(character as u8 - b'@'),
        'a'..='z' => Some(character as u8 - b'a' + 1),
        _ => None,
    }
}

fn cursor_key(final_byte: u8, app_cursor_keys: bool) -> Vec<u8> {
    let introducer = if app_cursor_keys { b'O' } else { b'[' };

    vec![0x1b, introducer, final_byte]
}

fn encode_mouse(
    event: MouseEvent,
    tracking: Tracking,
    encoding: Encoding,
    grid: Rect,
) -> Option<Vec<u8>> {
    let button = mouse_button(event.kind, tracking)?;
    let modifiers = mouse_modifiers(event.modifiers);
    let released = matches!(event.kind, MouseEventKind::Up(_));

    let column = event.column - grid.x + 1;
    let row = event.row - grid.y + 1;

    match encoding {
        Encoding::Sgr => {
            let report = button | modifiers;
            let final_byte = if released { 'm' } else { 'M' };

            Some(format!("\x1b[<{report};{column};{row}{final_byte}").into_bytes())
        }
        Encoding::Legacy => {
            let code = if released { 3 } else { button };
            let report = (code | modifiers) + 32;
            let column = u8::try_from(column + 32).ok()?;
            let row = u8::try_from(row + 32).ok()?;

            Some(vec![0x1b, b'[', b'M', report, column, row])
        }
    }
}

fn mouse_button(kind: MouseEventKind, tracking: Tracking) -> Option<u8> {
    match kind {
        MouseEventKind::Down(button) | MouseEventKind::Up(button) => Some(mouse_code(button)),
        MouseEventKind::Drag(button) => match tracking {
            Tracking::Buttons => None,
            Tracking::Drags | Tracking::Motion => Some(mouse_code(button) + 32),
        },
        MouseEventKind::Moved => match tracking {
            Tracking::Buttons | Tracking::Drags => None,
            Tracking::Motion => Some(35),
        },
        MouseEventKind::ScrollUp => Some(64),
        MouseEventKind::ScrollDown => Some(65),
        MouseEventKind::ScrollLeft => Some(66),
        MouseEventKind::ScrollRight => Some(67),
    }
}

fn mouse_code(button: MouseButton) -> u8 {
    match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
    }
}

fn mouse_modifiers(modifiers: KeyModifiers) -> u8 {
    let shift = if modifiers.contains(KeyModifiers::SHIFT) {
        4
    } else {
        0
    };
    let alt = if modifiers.contains(KeyModifiers::ALT) {
        8
    } else {
        0
    };
    let control = if modifiers.contains(KeyModifiers::CONTROL) {
        16
    } else {
        0
    };

    shift | alt | control
}

fn function_key(number: u8) -> Option<Vec<u8>> {
    let sequence: &[u8] = match number {
        1 => b"\x1bOP",
        2 => b"\x1bOQ",
        3 => b"\x1bOR",
        4 => b"\x1bOS",
        5 => b"\x1b[15~",
        6 => b"\x1b[17~",
        7 => b"\x1b[18~",
        8 => b"\x1b[19~",
        9 => b"\x1b[20~",
        10 => b"\x1b[21~",
        11 => b"\x1b[23~",
        12 => b"\x1b[24~",
        _ => return None,
    };

    Some(sequence.to_vec())
}

fn default_shell() -> String {
    env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string())
}

fn title(program: &str) -> String {
    Path::new(program)
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or(program)
        .to_string()
}

fn format_error(error: anyhow::Error) -> String {
    format!("{error:#}")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn control_keys_become_control_bytes() {
        assert_eq!(press(KeyCode::Char('c'), KeyModifiers::CONTROL), vec![0x03]);
        assert_eq!(press(KeyCode::Char(' '), KeyModifiers::CONTROL), vec![0x00]);
        assert_eq!(press(KeyCode::Char('['), KeyModifiers::CONTROL), vec![0x1b]);
    }

    #[test]
    fn alt_prefixes_an_escape() {
        assert_eq!(
            press(KeyCode::Char('b'), KeyModifiers::ALT),
            vec![0x1b, b'b']
        );
    }

    #[test]
    fn cursor_keys_follow_the_application_mode() {
        let key = KeyEvent::new(KeyCode::Up, KeyModifiers::NONE);

        assert_eq!(encode(key, false), Some(b"\x1b[A".to_vec()));
        assert_eq!(encode(key, true), Some(b"\x1bOA".to_vec()));
    }

    #[test]
    fn stepping_wraps_in_both_directions() {
        assert_eq!(wrap(0, 1, 3), 1);
        assert_eq!(wrap(2, 1, 3), 0);
        assert_eq!(wrap(0, -1, 3), 2);
        assert_eq!(wrap(0, 1, 1), 0);
    }

    #[test]
    fn selecting_a_tab_remembers_the_one_we_left() {
        let mut workspace = workspace("one", 3);

        workspace.select(2);
        workspace.select(0);

        assert_eq!(workspace.active, 0);
        assert_eq!(workspace.previous, 2);

        workspace.select(workspace.previous);

        assert_eq!(workspace.active, 2);
        assert_eq!(workspace.previous, 0);
    }

    #[test]
    fn selecting_a_tab_that_is_not_there_changes_nothing() {
        let mut workspace = workspace("one", 2);
        workspace.select(1);

        workspace.select(9);

        assert_eq!(workspace.active, 1);
        assert_eq!(workspace.previous, 0);
    }

    #[test]
    fn closing_a_tab_before_the_active_one_keeps_the_same_tab_selected() {
        let mut workspace = workspace("one", 3);
        workspace.select(2);

        workspace.close(0);

        assert_eq!(workspace.tabs.len(), 2);
        assert_eq!(workspace.active, 1);
    }

    #[test]
    fn closing_the_active_tab_falls_back_to_the_one_before_it() {
        let mut workspace = workspace("one", 3);
        workspace.select(2);

        workspace.close(2);

        assert_eq!(workspace.active, 1);
    }

    #[test]
    fn the_tab_we_left_follows_a_close() {
        let mut workspace = workspace("one", 3);
        workspace.select(2);
        workspace.select(1);

        workspace.close(0);

        assert_eq!(workspace.active, 0);
        assert_eq!(workspace.previous, 1);
    }

    #[test]
    fn closing_the_last_tab_empties_the_workspace() {
        let mut workspace = workspace("one", 1);

        let closed = workspace.close(0);

        assert_eq!(closed.id, SessionId(0));
        assert!(workspace.tabs.is_empty());
        assert_eq!(workspace.active, 0);
    }

    #[test]
    fn opening_a_directory_named_like_a_project_gets_its_own_name() {
        let taken = [workspace("notes", 1), workspace("notes-2", 1)];

        assert_eq!(free_name(&taken, "notes"), "notes-3");
        assert_eq!(free_name(&taken, "muxlo"), "muxlo");
    }

    #[test]
    fn the_saved_layout_records_the_tab_we_were_on_and_nothing_else() {
        let mut opened = workspace("one", 3);
        opened.select(2);
        let untouched = workspace("two", 0);

        let saved = saved_layout(&[opened, untouched]);

        assert_eq!(saved.workspaces[0].project, "one");
        assert_eq!(saved.workspaces[0].active, 2);
        assert_eq!(saved.workspaces[1].project, "two");
        assert_eq!(saved.workspaces[1].active, 0);
    }

    #[test]
    fn the_palette_filter_matches_the_label_in_any_case() {
        let choices = Keymap::default().palette();

        let labels = |filter: &str| {
            matching(choices.clone(), filter)
                .into_iter()
                .map(|choice| choice.label)
                .collect::<Vec<_>>()
        };

        assert_eq!(
            labels("PROJECT"),
            vec![
                "next project",
                "previous project",
                "first project",
                "last project"
            ]
        );
        assert_eq!(labels("waiting"), vec!["next waiting", "previous waiting"]);
        assert!(labels("teleport").is_empty());
    }

    fn press(code: KeyCode, modifiers: KeyModifiers) -> Vec<u8> {
        encode(KeyEvent::new(code, modifiers), false).expect("the key should map to bytes")
    }

    #[test]
    fn the_attention_jump_walks_every_project_in_order() {
        let mut one = workspace("one", 2);
        let mut two = workspace("two", 2);
        one.tabs[1].agent = Some(AgentState::Waiting);
        two.tabs[0].agent = Some(AgentState::Done);

        let mut workspaces = [one, two];

        assert_eq!(attention(&workspaces, 0, 1), Some((0, 1)));

        workspaces[0].active = 1;

        assert_eq!(attention(&workspaces, 0, 1), Some((1, 0)));
    }

    #[test]
    fn the_attention_jump_wraps_and_steps_back() {
        let mut one = workspace("one", 2);
        one.tabs[1].agent = Some(AgentState::Waiting);
        let mut two = workspace("two", 1);
        two.tabs[0].agent = Some(AgentState::Done);

        let mut workspaces = [one, two];

        assert_eq!(attention(&workspaces, 1, 1), Some((0, 1)));
        assert_eq!(attention(&workspaces, 1, -1), Some((0, 1)));

        workspaces[0].active = 1;

        assert_eq!(attention(&workspaces, 0, -1), Some((1, 0)));
    }

    #[test]
    fn a_working_agent_is_not_waiting_for_us() {
        let mut only = workspace("one", 1);
        only.tabs[0].agent = Some(AgentState::Working);

        assert_eq!(attention(&[only], 0, 1), None);
    }

    #[test]
    fn nothing_to_jump_to_when_no_agent_reported() {
        let workspaces = [workspace("one", 2)];

        assert_eq!(attention(&workspaces, 0, 1), None);
    }

    fn workspace(name: &str, tabs: usize) -> Workspace {
        Workspace {
            project: Project {
                name: name.to_string(),
                path: PathBuf::from(env!("CARGO_MANIFEST_DIR")),
                tabs: Vec::new(),
            },
            pending: None,
            tabs: (0..tabs).map(tab).collect(),
            active: 0,
            previous: 0,
        }
    }

    fn tab(index: usize) -> Tab {
        Tab {
            id: SessionId(index as u64),
            title: "sh".to_string(),
            size: STARTUP_SIZE,
            agent: None,
        }
    }
}
