use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::cell::{Cell as TermCell, Flags};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{Color as VteColor, NamedColor, Rgb};
use serde::{Deserialize, Serialize};

use crate::session::TerminalSize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screen {
    pub size: TerminalSize,
    pub cells: Vec<Cell>,
    pub cursor: Option<Cursor>,
    pub app_cursor_keys: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    pub row: u16,
    pub col: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cell {
    pub ch: char,
    pub fg: Color,
    pub bg: Color,
    pub style: Style,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Color {
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Style {
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
    pub strikeout: bool,
}

impl Screen {
    pub fn row(&self, row: u16) -> &[Cell] {
        let cols = self.size.cols as usize;
        let start = row as usize * cols;

        &self.cells[start..start + cols]
    }

    pub fn rows(&self) -> impl Iterator<Item = &[Cell]> {
        self.cells.chunks_exact(self.size.cols as usize)
    }

    pub fn text(&self, row: u16) -> String {
        self.row(row)
            .iter()
            .map(|cell| cell.ch)
            .collect::<String>()
            .trim_end()
            .to_string()
    }
}

pub(super) fn capture<T: EventListener>(term: &Term<T>) -> Screen {
    let size = TerminalSize {
        rows: term.screen_lines() as u16,
        cols: term.columns() as u16,
    };

    let content = term.renderable_content();
    let offset = content.display_offset as i32;
    let visible = content.mode.contains(TermMode::SHOW_CURSOR);
    let point = content.cursor.point;

    let cells = content
        .display_iter
        .map(|indexed| cell(indexed.cell))
        .collect();
    let row = point.line.0 + offset;

    let cursor = (visible && (0..size.rows as i32).contains(&row)).then_some(Cursor {
        row: row as u16,
        col: point.column.0 as u16,
    });

    Screen {
        size,
        cells,
        cursor,
        app_cursor_keys: content.mode.contains(TermMode::APP_CURSOR),
    }
}

fn cell(source: &TermCell) -> Cell {
    let flags = source.flags;

    Cell {
        ch: if flags.contains(Flags::HIDDEN) {
            ' '
        } else {
            source.c
        },
        fg: color(source.fg),
        bg: color(source.bg),
        style: Style {
            bold: flags.contains(Flags::BOLD),
            dim: flags.contains(Flags::DIM),
            italic: flags.contains(Flags::ITALIC),
            underline: flags.intersects(Flags::ALL_UNDERLINES),
            inverse: flags.contains(Flags::INVERSE),
            strikeout: flags.contains(Flags::STRIKEOUT),
        },
    }
}

fn color(source: VteColor) -> Color {
    match source {
        VteColor::Spec(Rgb { r, g, b }) => Color::Rgb(r, g, b),
        VteColor::Indexed(index) => Color::Indexed(index),
        VteColor::Named(named) => named_color(named),
    }
}

fn named_color(named: NamedColor) -> Color {
    match named {
        NamedColor::Black | NamedColor::DimBlack => Color::Indexed(0),
        NamedColor::Red | NamedColor::DimRed => Color::Indexed(1),
        NamedColor::Green | NamedColor::DimGreen => Color::Indexed(2),
        NamedColor::Yellow | NamedColor::DimYellow => Color::Indexed(3),
        NamedColor::Blue | NamedColor::DimBlue => Color::Indexed(4),
        NamedColor::Magenta | NamedColor::DimMagenta => Color::Indexed(5),
        NamedColor::Cyan | NamedColor::DimCyan => Color::Indexed(6),
        NamedColor::White | NamedColor::DimWhite => Color::Indexed(7),
        NamedColor::BrightBlack => Color::Indexed(8),
        NamedColor::BrightRed => Color::Indexed(9),
        NamedColor::BrightGreen => Color::Indexed(10),
        NamedColor::BrightYellow => Color::Indexed(11),
        NamedColor::BrightBlue => Color::Indexed(12),
        NamedColor::BrightMagenta => Color::Indexed(13),
        NamedColor::BrightCyan => Color::Indexed(14),
        NamedColor::BrightWhite => Color::Indexed(15),
        NamedColor::Foreground
        | NamedColor::Background
        | NamedColor::Cursor
        | NamedColor::BrightForeground
        | NamedColor::DimForeground => Color::Default,
    }
}
