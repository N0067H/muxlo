use std::env;
use std::thread;
use std::time::Duration;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use anyhow::{Result, anyhow, bail};

use muxlo::session::{Session, SessionConfig, TerminalSize};

fn main() -> Result<()> {
    let options = Options::parse(env::args().skip(1))?;

    let mut config = SessionConfig::new(&options.program, options.size);
    config.args = options.args.clone();

    let session = Session::spawn(config)?;

    thread::sleep(Duration::from_millis(options.wait));

    if let Some(input) = &options.input {
        session.write_input(input.as_bytes())?;
        thread::sleep(Duration::from_millis(options.wait));
    }

    if let Some(size) = options.resize {
        session.resize(size)?;
        thread::sleep(Duration::from_millis(options.wait));

        println!("resized to {}x{}", size.rows, size.cols);
    }

    print_screen(&session)?;

    Ok(())
}

struct Options {
    size: TerminalSize,
    resize: Option<TerminalSize>,
    wait: u64,
    input: Option<String>,
    program: String,
    args: Vec<String>,
}

impl Options {
    fn parse(args: impl Iterator<Item = String>) -> Result<Self> {
        let mut options = Self {
            size: TerminalSize { rows: 24, cols: 80 },
            resize: None,
            wait: 500,
            input: None,
            program: String::new(),
            args: Vec::new(),
        };

        let mut args = args.peekable();

        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--size" => options.size = parse_size(&next(&mut args, "--size")?)?,
                "--resize" => options.resize = Some(parse_size(&next(&mut args, "--resize")?)?),
                "--wait" => options.wait = next(&mut args, "--wait")?.parse()?,
                "--input" => options.input = Some(unescape(&next(&mut args, "--input")?)),
                "--" => break,
                other => bail!("unknown option {other}"),
            }
        }

        options.program = args.next().ok_or_else(|| anyhow!("no program given"))?;
        options.args = args.collect();

        Ok(options)
    }
}

fn next(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String> {
    args.next().ok_or_else(|| anyhow!("{flag} needs a value"))
}

fn parse_size(text: &str) -> Result<TerminalSize> {
    let (rows, cols) = text
        .split_once('x')
        .ok_or_else(|| anyhow!("expected ROWSxCOLS"))?;

    Ok(TerminalSize {
        rows: rows.parse()?,
        cols: cols.parse()?,
    })
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();

    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }

        match chars.next() {
            Some('e') => out.push('\u{1b}'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }

    out
}

fn print_screen(session: &Session) -> Result<()> {
    let size = session.size()?;
    println!("--- screen {}x{} ---", size.rows, size.cols);

    let rows = session.with_screen(|term| {
        let grid = term.grid();

        (0..grid.screen_lines())
            .map(|line| {
                (0..grid.columns())
                    .map(|column| grid[Line(line as i32)][Column(column)].c)
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect::<Vec<_>>()
    })?;

    for (index, row) in rows.iter().enumerate() {
        println!("{index:>3} |{row}|");
    }

    Ok(())
}
