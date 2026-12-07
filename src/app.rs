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

use crate::session::screen::{self, Screen};
use crate::session::{Manager, Session, SessionConfig, SessionId, TerminalSize};

const SIDEBAR_WIDTH: u16 = 20;
const FRAME: Duration = Duration::from_millis(16);
const STARTUP_SIZE: TerminalSize = TerminalSize { rows: 24, cols: 80 };

const NAVIGATION_HINT: &str = "i term  n new  x close  h/l switch  : command  q quit";
const TERMINAL_HINT: &str = "ctrl+g navigation";

pub fn run() -> Result<()> {
    let mut terminal = ratatui::try_init().context("could not set up the terminal")?;

    let outcome = App::new().and_then(|mut app| app.run(&mut terminal));
    let restored = ratatui::try_restore().context("could not restore the terminal");

    outcome.and(restored)
}

struct App {
    manager: Manager,
    tabs: Vec<Tab>,
    active: usize,
    size: TerminalSize,
    screen: Option<Screen>,
    mode: Mode,
    command: String,
    message: Option<String>,
    quit: bool,
}

struct Tab {
    id: SessionId,
    title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Navigation,
    Terminal,
    Command,
}

impl App {
    fn new() -> Result<Self> {
        let mut app = Self {
            manager: Manager::new(),
            tabs: Vec::new(),
            active: 0,
            size: STARTUP_SIZE,
            screen: None,
            mode: Mode::Terminal,
            command: String::new(),
            message: None,
            quit: false,
        };

        app.spawn(&default_shell(), Vec::new())?;

        Ok(app)
    }

    fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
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

        for session in self.tabs.iter().filter_map(|tab| self.manager.get(tab.id)) {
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

    fn active_session(&self) -> Option<&Session> {
        let tab = self.tabs.get(self.active)?;

        self.manager.get(tab.id)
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
                Mode::Terminal => Mode::Navigation,
                Mode::Navigation | Mode::Command => Mode::Terminal,
            };
            self.command.clear();

            return;
        }

        match self.mode {
            Mode::Terminal => self.send_key(key),
            Mode::Navigation => self.navigate(key),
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

    fn navigate(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('i') | KeyCode::Enter => self.mode = Mode::Terminal,
            KeyCode::Char(':') => self.mode = Mode::Command,
            KeyCode::Char('n') => self.open(&default_shell(), Vec::new()),
            KeyCode::Char('x') => self.close(self.active),
            KeyCode::Char('h') | KeyCode::Left | KeyCode::BackTab => self.select_previous(),
            KeyCode::Char('l') | KeyCode::Right | KeyCode::Tab => self.select_next(),
            KeyCode::Char(digit @ '1'..='9') => self.select(digit as usize - '1' as usize),
            _ => {}
        }
    }

    fn edit_command(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.command.clear();
                self.mode = Mode::Navigation;
            }
            KeyCode::Enter => {
                let line = mem::take(&mut self.command);
                self.mode = Mode::Navigation;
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

                self.open(&program, args);
            }
            "close" => self.close(self.active),
            "quit" | "q" => self.quit = true,
            other => self.message = Some(format!("unknown command: {other}")),
        }
    }
}

impl App {
    fn open(&mut self, program: &str, args: Vec<String>) {
        self.message = self.spawn(program, args).err().map(format_error);
    }

    fn spawn(&mut self, program: &str, args: Vec<String>) -> Result<()> {
        let mut config = SessionConfig::new(program, self.size);
        config.args = args;
        config.cwd = env::current_dir().ok();

        let id = self.manager.spawn(config)?;

        self.tabs.push(Tab {
            id,
            title: title(program),
        });
        self.active = self.tabs.len() - 1;

        Ok(())
    }

    fn close(&mut self, index: usize) {
        let tab = self.tabs.remove(index);
        self.manager.remove(tab.id);

        if self.tabs.is_empty() {
            self.active = 0;
            self.quit = true;

            return;
        }

        if self.active >= index && self.active > 0 {
            self.active -= 1;
        }
    }

    fn close_exited(&mut self) {
        let exited: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| self.is_finished(tab.id))
            .map(|(index, _)| index)
            .collect();

        for index in exited.into_iter().rev() {
            self.close(index);
        }
    }

    fn is_finished(&self, id: SessionId) -> bool {
        match self.manager.get(id) {
            Some(session) => !matches!(session.exit_status(), Ok(None)),
            None => true,
        }
    }

    fn select(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = index;
        }
    }

    fn select_next(&mut self) {
        self.active = (self.active + 1) % self.tabs.len();
    }

    fn select_previous(&mut self) {
        self.active = (self.active + self.tabs.len() - 1) % self.tabs.len();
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

        let [header, list] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(inner);

        frame.render_widget(
            Paragraph::new("muxlo").style(Style::new().add_modifier(Modifier::BOLD)),
            header,
        );

        let lines: Vec<Line> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| tab_line(index, tab, index == self.active))
            .collect();

        frame.render_widget(Paragraph::new(lines), list);
    }

    fn render_grid(&self, frame: &mut Frame, area: Rect) {
        let Some(screen) = &self.screen else {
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

        if self.mode != Mode::Terminal {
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
        if self.mode == Mode::Command {
            let prompt = format!(":{}", self.command);
            let column = area.x + prompt.chars().count() as u16;

            frame.render_widget(Paragraph::new(prompt), area);
            frame.set_cursor_position(Position::new(
                column.min(area.right().saturating_sub(1)),
                area.y,
            ));

            return;
        }

        let (label, accent, hint) = if self.mode == Mode::Navigation {
            ("NAV", Color::Cyan, NAVIGATION_HINT)
        } else {
            ("TERM", Color::Green, TERMINAL_HINT)
        };

        let position = match self.tabs.get(self.active) {
            Some(tab) => format!(" {}/{} {}  ", self.active + 1, self.tabs.len(), tab.title),
            None => String::new(),
        };

        let trailing = self.message.clone().unwrap_or_else(|| hint.to_string());

        let line = Line::from(vec![
            Span::styled(
                format!(" {label} "),
                Style::new().fg(Color::Black).bg(accent),
            ),
            Span::raw(position),
            Span::styled(trailing, Style::new().add_modifier(Modifier::DIM)),
        ]);

        frame.render_widget(Paragraph::new(line), area);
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

fn tab_line(index: usize, tab: &Tab, active: bool) -> Line<'static> {
    let marker = if active { '>' } else { ' ' };
    let style = if active {
        Style::new().add_modifier(Modifier::BOLD)
    } else {
        Style::new().add_modifier(Modifier::DIM)
    };

    Line::styled(format!("{marker} {} {}", index + 1, tab.title), style)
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
    fn closing_a_tab_before_the_active_one_keeps_the_same_tab_selected() {
        let mut app = app_with(3);
        app.select(2);

        app.close(0);

        assert_eq!(app.tabs.len(), 2);
        assert_eq!(app.active, 1);
        assert!(!app.quit);
    }

    #[test]
    fn closing_the_active_tab_falls_back_to_the_one_before_it() {
        let mut app = app_with(3);
        app.select(2);

        app.close(2);

        assert_eq!(app.active, 1);
        assert!(!app.quit);
    }

    #[test]
    fn closing_the_last_tab_quits() {
        let mut app = app_with(1);

        app.close(0);

        assert!(app.tabs.is_empty());
        assert!(app.quit);
    }

    fn press(code: KeyCode, modifiers: KeyModifiers) -> Vec<u8> {
        encode(KeyEvent::new(code, modifiers), false).expect("the key should map to bytes")
    }

    fn app_with(tabs: usize) -> App {
        let mut app = App {
            manager: Manager::new(),
            tabs: Vec::new(),
            active: 0,
            size: STARTUP_SIZE,
            screen: None,
            mode: Mode::Terminal,
            command: String::new(),
            message: None,
            quit: false,
        };

        for _ in 0..tabs {
            app.spawn("sh", Vec::new()).expect("the shell should start");
        }

        app
    }
}
