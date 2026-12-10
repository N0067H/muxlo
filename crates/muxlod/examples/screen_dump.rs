use std::env;
use std::thread;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};

use muxlo_protocol::screen::TerminalSize;
use muxlod::session::{Session, SessionConfig};

fn main() -> Result<()> {
    let options = Options::parse(env::args().skip(1))?;

    let mut config = SessionConfig::new(&options.program, options.size);
    config.args = options.args.clone();

    let session = Session::spawn("dump".to_string(), config)?;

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
    let screen = session
        .screen(0, Duration::ZERO)?
        .unwrap_or_else(|| unreachable!("revision 0 is never current"));
    println!("--- screen {}x{} ---", screen.size.rows, screen.size.cols);

    for row in 0..screen.size.rows {
        println!("{row:>3} |{}|", screen.text(row));
    }

    Ok(())
}
