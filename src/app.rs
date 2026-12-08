use std::env;
use std::ffi::OsStr;
use std::mem;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use ratatui::DefaultTerminal;
use ratatui::Frame;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::project::{Project, Registry};
use crate::session::screen::{self, Screen};
use crate::session::{Manager, Session, SessionConfig, SessionId, TerminalSize};

pub mod layout;

const SIDEBAR_WIDTH: u16 = 20;
const FRAME: Duration = Duration::from_millis(16);
const STARTUP_SIZE: TerminalSize = TerminalSize { rows: 24, cols: 80 };

const NORMAL_HINT: &str = "i insert  h/l tab  j/k project  g goto  space menu  :q quit";
const GOTO_HINT: &str = "g  n/p tab  a last used  h/l first/last tab  g/e first/last project";
const SPACE_HINT: &str = "space  n new tab  q close tab";
const INSERT_HINT: &str = "ctrl+g normal";
const EMPTY_HINT: &str = "no tabs here - press space n to open one";

pub fn run() -> Result<()> {
    let mut terminal = ratatui::try_init().context("could not set up the terminal")?;

    let outcome = App::new().and_then(|mut app| app.run(&mut terminal));
    let restored = ratatui::try_restore().context("could not restore the terminal");

    outcome.and(restored)
}

struct App {
    manager: Manager,
    workspaces: Vec<Workspace>,
    active: usize,
    size: TerminalSize,
    screen: Option<Screen>,
    mode: Mode,
    command: String,
    message: Option<String>,
    quit: bool,
}

struct Workspace {
    project: Project,
    pending: Option<Vec<layout::Tab>>,
    tabs: Vec<Tab>,
    active: usize,
    previous: usize,
}

struct Tab {
    id: SessionId,
    title: String,
    program: String,
    args: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Normal(Option<Prefix>),
    Insert,
    Command,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prefix {
    Goto,
    Space,
}

impl App {
    fn new() -> Result<Self> {
        let registry = Registry::load()?;
        let mut saved = layout::Layout::load()?;

        let mut projects = registry.projects().to_vec();

        if projects.is_empty() {
            projects.push(working_directory()?);
        }

        let workspaces: Vec<Workspace> = projects
            .into_iter()
            .map(|project| {
                let restored = saved.take(&project.name);

                let active = restored.as_ref().map_or(0, |workspace| workspace.active);

                Workspace {
                    pending: Some(restored.map_or_else(Vec::new, |workspace| workspace.tabs)),
                    project,
                    tabs: Vec::new(),
                    active,
                    previous: active,
                }
            })
            .collect();

        let start = saved
            .active
            .and_then(|name| position(&workspaces, &name))
            .unwrap_or(0);

        let mut app = Self {
            manager: Manager::new(),
            workspaces,
            active: start,
            size: STARTUP_SIZE,
            screen: None,
            mode: Mode::Insert,
            command: String::new(),
            message: None,
            quit: false,
        };

        app.enter(start);

        Ok(app)
    }

    fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        let outcome = self.event_loop(terminal);
        let saved = self.saved_layout().save();

        outcome.and(saved)
    }

    fn event_loop(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        while !self.quit {
            terminal
                .autoresize()
                .context("could not read the terminal size")?;

            self.sync_size(terminal.get_frame().area())?;
            self.refresh()?;

            terminal
                .draw(|frame| self.render(frame))
                .context("could not draw the interface")?;

            self.handle_events()?;
            self.close_exited();
        }

        Ok(())
    }

    fn sync_size(&mut self, area: Rect) -> Result<()> {
        let grid = panes(area).grid;

        if grid.width == 0 || grid.height == 0 {
            return Ok(());
        }

        self.size = TerminalSize {
            rows: grid.height,
            cols: grid.width,
        };

        for session in self
            .workspaces
            .iter()
            .flat_map(|workspace| &workspace.tabs)
            .filter_map(|tab| self.manager.get(tab.id))
        {
            if session.size()? != self.size {
                session.resize(self.size)?;
            }
        }

        Ok(())
    }

    fn refresh(&mut self) -> Result<()> {
        let screen = self.active_session().map(Session::screen).transpose()?;
        self.screen = screen;

        Ok(())
    }

    fn workspace(&self) -> &Workspace {
        &self.workspaces[self.active]
    }

    fn active_session(&self) -> Option<&Session> {
        let workspace = self.workspace();
        let tab = workspace.tabs.get(workspace.active)?;

        self.manager.get(tab.id)
    }

    fn saved_layout(&self) -> layout::Layout {
        let workspaces = self
            .workspaces
            .iter()
            .map(|workspace| layout::Workspace {
                project: workspace.project.name.clone(),
                active: workspace.active,
                tabs: match &workspace.pending {
                    Some(pending) => pending.clone(),
                    None => workspace.tabs.iter().map(Tab::saved).collect(),
                },
            })
            .collect();

        layout::Layout {
            active: Some(self.workspace().project.name.clone()),
            workspaces,
        }
    }
}

impl App {
    fn handle_events(&mut self) -> Result<()> {
        if !event::poll(FRAME).context("could not wait for a terminal event")? {
            return Ok(());
        }

        if let Event::Key(key) = event::read().context("could not read a terminal event")? {
            self.handle_key(key);
        }

        Ok(())
    }

    fn handle_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Char('g') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.mode = match self.mode {
                Mode::Insert => Mode::Normal(None),
                Mode::Normal(_) | Mode::Command => Mode::Insert,
            };
            self.command.clear();

            return;
        }

        match self.mode {
            Mode::Insert => self.send_key(key),
            Mode::Normal(None) => self.normal(key),
            Mode::Normal(Some(Prefix::Goto)) => self.goto(key),
            Mode::Normal(Some(Prefix::Space)) => self.space(key),
            Mode::Command => self.edit_command(key),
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

        let Some(session) = self.active_session() else {
            return;
        };

        self.message = session.write_input(&bytes).err().map(format_error);
    }

    fn normal(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('i') => self.mode = Mode::Insert,
            KeyCode::Char(':') => self.mode = Mode::Command,
            KeyCode::Char('g') => self.mode = Mode::Normal(Some(Prefix::Goto)),
            KeyCode::Char(' ') => self.mode = Mode::Normal(Some(Prefix::Space)),
            KeyCode::Char('h') | KeyCode::Left => self.step_tab(-1),
            KeyCode::Char('l') | KeyCode::Right => self.step_tab(1),
            KeyCode::Char('k') | KeyCode::Up => self.step_project(-1),
            KeyCode::Char('j') | KeyCode::Down => self.step_project(1),
            KeyCode::Char(digit @ '1'..='9') => self.select_tab(digit as usize - '1' as usize),
            _ => {}
        }
    }

    fn goto(&mut self, key: KeyEvent) {
        self.mode = Mode::Normal(None);

        let tabs = self.workspace().tabs.len();
        let projects = self.workspaces.len();

        match key.code {
            KeyCode::Char('n') => self.step_tab(1),
            KeyCode::Char('p') => self.step_tab(-1),
            KeyCode::Char('a') => self.select_tab(self.workspace().previous),
            KeyCode::Char('h') => self.select_tab(0),
            KeyCode::Char('l') => self.select_tab(tabs.saturating_sub(1)),
            KeyCode::Char('g') => self.enter(0),
            KeyCode::Char('e') => self.enter(projects - 1),
            _ => {}
        }
    }

    fn space(&mut self, key: KeyEvent) {
        self.mode = Mode::Normal(None);

        match key.code {
            KeyCode::Char('n') => self.open_tab(&default_shell(), Vec::new()),
            KeyCode::Char('q') => self.close_active_tab(),
            _ => {}
        }
    }

    fn edit_command(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.command.clear();
                self.mode = Mode::Normal(None);
            }
            KeyCode::Enter => {
                let line = mem::take(&mut self.command);
                self.mode = Mode::Normal(None);
                self.run_command(&line);
            }
            KeyCode::Backspace => {
                self.command.pop();
            }
            KeyCode::Char(character) => self.command.push(character),
            _ => {}
        }
    }

    fn run_command(&mut self, line: &str) {
        let mut words = line.split_whitespace();

        let Some(command) = words.next() else {
            return;
        };

        match command {
            "new" => {
                let program = words.next().map_or_else(default_shell, str::to_string);
                let args = words.map(str::to_string).collect();

                self.open_tab(&program, args);
            }
            "close" => self.close_active_tab(),
            "project" => match words.next() {
                Some(name) => self.open_project(name),
                None => self.message = Some("project needs a name".to_string()),
            },
            "quit" | "q" => self.quit = true,
            other => self.message = Some(format!("unknown command: {other}")),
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

    fn step_project(&mut self, step: isize) {
        self.enter(wrap(self.active, step, self.workspaces.len()));
    }

    fn open_tab(&mut self, program: &str, args: Vec<String>) {
        self.message = self.spawn_tab(program, args).err().map(format_error);
    }

    fn spawn_tab(&mut self, program: &str, args: Vec<String>) -> Result<()> {
        let mut config = SessionConfig::new(program, self.size);
        config.args = args.clone();
        config.cwd = Some(self.workspace().project.path.clone());

        let id = self.manager.spawn(config)?;

        let workspace = &mut self.workspaces[self.active];
        workspace.tabs.push(Tab {
            id,
            title: title(program),
            program: program.to_string(),
            args,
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
        let tab = self.workspaces[workspace].tabs.remove(index);
        self.manager.remove(tab.id);

        let open = &mut self.workspaces[workspace];

        if open.tabs.is_empty() {
            open.active = 0;
            open.previous = 0;

            if workspace == self.active {
                self.mode = Mode::Normal(None);
            }

            return;
        }

        open.active = shift(open.active, index);
        open.previous = shift(open.previous, index);
    }

    fn close_exited(&mut self) {
        let exited: Vec<(usize, usize)> = self
            .workspaces
            .iter()
            .enumerate()
            .flat_map(|(workspace, open)| {
                open.tabs
                    .iter()
                    .enumerate()
                    .filter(|(_, tab)| self.is_finished(tab.id))
                    .map(move |(index, _)| (workspace, index))
            })
            .collect();

        for (workspace, index) in exited.into_iter().rev() {
            self.close_tab(workspace, index);
        }
    }

    fn is_finished(&self, id: SessionId) -> bool {
        match self.manager.get(id) {
            Some(session) => !matches!(session.exit_status(), Ok(None)),
            None => true,
        }
    }

    fn select_tab(&mut self, index: usize) {
        let workspace = &mut self.workspaces[self.active];

        if index >= workspace.tabs.len() || index == workspace.active {
            return;
        }

        workspace.previous = workspace.active;
        workspace.active = index;
    }

    fn step_tab(&mut self, step: isize) {
        let workspace = self.workspace();
        let length = workspace.tabs.len();

        if length == 0 {
            return;
        }

        let next = wrap(workspace.active, step, length);

        self.select_tab(next);
    }
}

impl App {
    fn render(&self, frame: &mut Frame) {
        let panes = panes(frame.area());

        self.render_sidebar(frame, panes.sidebar);
        self.render_grid(frame, panes.grid);
        self.render_status(frame, panes.status);
    }

    fn render_sidebar(&self, frame: &mut Frame, area: Rect) {
        let block = Block::new().borders(Borders::RIGHT);
        let inner = block.inner(area);

        frame.render_widget(block, area);

        let mut lines = vec![section("PROJECTS")];

        for (index, workspace) in self.workspaces.iter().enumerate() {
            lines.push(entry(&workspace.project.name, index == self.active));
        }

        lines.push(Line::raw(""));
        lines.push(section("TABS"));

        let workspace = self.workspace();

        for (index, tab) in workspace.tabs.iter().enumerate() {
            let label = format!("{} {}", index + 1, tab.title);

            lines.push(entry(&label, index == workspace.active));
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

    fn render_status(&self, frame: &mut Frame, area: Rect) {
        let badge = badge(self.mode);

        if self.mode == Mode::Command {
            let prompt = format!(" :{}", self.command);
            let column = area.x + (badge.width() + prompt.chars().count()) as u16;

            frame.render_widget(
                Paragraph::new(Line::from(vec![badge, Span::raw(prompt)])),
                area,
            );
            frame.set_cursor_position(Position::new(
                column.min(area.right().saturating_sub(1)),
                area.y,
            ));

            return;
        }

        let workspace = self.workspace();

        let position = match workspace.tabs.get(workspace.active) {
            Some(tab) => format!(
                " {}  {}/{} {}  ",
                workspace.project.name,
                workspace.active + 1,
                workspace.tabs.len(),
                tab.title
            ),
            None => format!(" {}  no tabs  ", workspace.project.name),
        };

        let trailing = self
            .message
            .clone()
            .unwrap_or_else(|| self.mode.hint().to_string());

        let line = Line::from(vec![
            badge,
            Span::raw(position),
            Span::styled(trailing, Style::new().add_modifier(Modifier::DIM)),
        ]);

        frame.render_widget(Paragraph::new(line), area);
    }
}

impl Mode {
    fn label(self) -> (&'static str, Color) {
        match self {
            Mode::Normal(_) | Mode::Command => ("NOR", Color::Cyan),
            Mode::Insert => ("INS", Color::Green),
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Mode::Normal(None) | Mode::Command => NORMAL_HINT,
            Mode::Normal(Some(Prefix::Goto)) => GOTO_HINT,
            Mode::Normal(Some(Prefix::Space)) => SPACE_HINT,
            Mode::Insert => INSERT_HINT,
        }
    }
}

impl Tab {
    fn saved(&self) -> layout::Tab {
        layout::Tab {
            program: self.program.clone(),
            args: self.args.clone(),
        }
    }
}

struct Panes {
    sidebar: Rect,
    grid: Rect,
    status: Rect,
}

fn panes(area: Rect) -> Panes {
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

fn entry(label: &str, active: bool) -> Line<'static> {
    let marker = if active { '>' } else { ' ' };
    let style = if active {
        Style::new().add_modifier(Modifier::BOLD)
    } else {
        Style::new().add_modifier(Modifier::DIM)
    };

    Line::styled(format!("{marker} {label}"), style)
}

fn position(workspaces: &[Workspace], name: &str) -> Option<usize> {
    workspaces
        .iter()
        .position(|workspace| workspace.project.name == name)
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

fn working_directory() -> Result<Project> {
    let path = env::current_dir().context("could not read the working directory")?;

    Ok(Project {
        name: directory_name(&path),
        path,
    })
}

fn directory_name(path: &Path) -> String {
    path.file_name()
        .and_then(OsStr::to_str)
        .unwrap_or("workspace")
        .to_string()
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
    fn closing_a_tab_before_the_active_one_keeps_the_same_tab_selected() {
        let mut app = app_with(1, 3);
        app.select_tab(2);

        app.close_tab(0, 0);

        assert_eq!(app.workspace().tabs.len(), 2);
        assert_eq!(app.workspace().active, 1);
        assert!(!app.quit);
    }

    #[test]
    fn closing_the_active_tab_falls_back_to_the_one_before_it() {
        let mut app = app_with(1, 3);
        app.select_tab(2);

        app.close_tab(0, 2);

        assert_eq!(app.workspace().active, 1);
    }

    #[test]
    fn closing_the_last_tab_leaves_an_empty_workspace() {
        let mut app = app_with(1, 1);

        app.close_tab(0, 0);

        assert!(app.workspace().tabs.is_empty());
        assert_eq!(app.mode, Mode::Normal(None));
        assert!(!app.quit);
    }

    #[test]
    fn switching_projects_leaves_the_other_tabs_running() {
        let mut app = app_with(2, 2);

        app.step_project(1);
        app.open_tab("sh", Vec::new());

        assert_eq!(app.active, 1);
        assert_eq!(app.workspaces[0].tabs.len(), 2);
        assert_eq!(app.workspaces[1].tabs.len(), 1);

        for tab in app.workspaces.iter().flat_map(|workspace| &workspace.tabs) {
            assert!(!app.is_finished(tab.id));
        }
    }

    #[test]
    fn a_workspace_keeps_its_own_selected_tab() {
        let mut app = app_with(2, 3);
        app.select_tab(2);

        app.step_project(1);
        app.open_tab("sh", Vec::new());
        app.open_tab("sh", Vec::new());
        app.select_tab(0);

        app.step_project(-1);

        assert_eq!(app.active, 0);
        assert_eq!(app.workspace().active, 2);
    }

    #[test]
    fn the_saved_layout_keeps_a_workspace_nobody_opened() {
        let mut app = app_with(2, 1);
        app.workspaces[1].pending = Some(vec![layout::Tab {
            program: "vim".to_string(),
            args: vec!["-u".to_string(), "NONE".to_string()],
        }]);

        let saved = app.saved_layout();

        assert_eq!(saved.active.as_deref(), Some("one"));
        assert_eq!(saved.workspaces[0].tabs.len(), 1);
        assert_eq!(saved.workspaces[1].tabs[0].program, "vim");
    }

    #[test]
    fn goto_last_used_toggles_between_two_tabs() {
        let mut app = app_with(1, 3);
        app.mode = Mode::Normal(None);
        app.select_tab(2);

        app.key('g');
        app.key('a');
        assert_eq!(app.workspace().active, 0);

        app.key('g');
        app.key('a');
        assert_eq!(app.workspace().active, 2);
    }

    #[test]
    fn a_prefix_waits_for_one_key_and_then_clears() {
        let mut app = app_with(1, 2);
        app.mode = Mode::Normal(None);

        app.key('g');
        assert_eq!(app.mode, Mode::Normal(Some(Prefix::Goto)));

        app.key('n');
        assert_eq!(app.mode, Mode::Normal(None));
        assert_eq!(app.workspace().active, 1);
    }

    #[test]
    fn escape_drops_a_pending_prefix_without_acting() {
        let mut app = app_with(1, 2);
        app.mode = Mode::Normal(None);
        app.select_tab(1);

        app.key(' ');
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

        assert_eq!(app.mode, Mode::Normal(None));
        assert_eq!(app.workspace().tabs.len(), 2);
        assert_eq!(app.workspace().active, 1);
    }

    #[test]
    fn space_q_closes_the_active_tab() {
        let mut app = app_with(1, 2);
        app.mode = Mode::Normal(None);

        app.key(' ');
        app.key('q');

        assert_eq!(app.workspace().tabs.len(), 1);
    }

    #[test]
    fn the_last_used_tab_follows_a_close() {
        let mut app = app_with(1, 3);
        app.select_tab(2);
        app.select_tab(1);

        app.close_tab(0, 0);

        assert_eq!(app.workspace().active, 0);
        assert_eq!(app.workspace().previous, 1);
    }

    fn press(code: KeyCode, modifiers: KeyModifiers) -> Vec<u8> {
        encode(KeyEvent::new(code, modifiers), false).expect("the key should map to bytes")
    }

    impl App {
        fn key(&mut self, character: char) {
            self.handle_key(KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE));
        }
    }

    fn app_with(projects: usize, tabs: usize) -> App {
        let names = ["one", "two", "three"];
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

        let workspaces = (0..projects)
            .map(|index| Workspace {
                project: Project {
                    name: names[index].to_string(),
                    path: path.clone(),
                },
                pending: None,
                tabs: Vec::new(),
                active: 0,
                previous: 0,
            })
            .collect();

        let mut app = App {
            manager: Manager::new(),
            workspaces,
            active: 0,
            size: STARTUP_SIZE,
            screen: None,
            mode: Mode::Insert,
            command: String::new(),
            message: None,
            quit: false,
        };

        for _ in 0..tabs {
            app.spawn_tab("sh", Vec::new())
                .expect("the shell should start");
        }

        app.select_tab(0);

        app
    }
}
