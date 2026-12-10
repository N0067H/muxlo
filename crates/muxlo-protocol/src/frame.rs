use std::io::{ErrorKind, Read, Write};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde::de::DeserializeOwned;

pub const VERSION: u16 = 4;
pub const MAX_FRAME: u32 = 8 * 1024 * 1024;

pub fn write<W: Write, T: Serialize>(writer: &mut W, value: &T) -> Result<()> {
    let payload = postcard::to_stdvec(value).context("could not encode a message")?;

    let length = u32::try_from(payload.len())
        .ok()
        .filter(|length| *length <= MAX_FRAME)
        .with_context(|| format!("a {} byte message is over the limit", payload.len()))?;

    writer
        .write_all(&length.to_le_bytes())
        .context("could not write a message header")?;
    writer
        .write_all(&payload)
        .context("could not write a message")?;
    writer.flush().context("could not flush a message")?;

    Ok(())
}

pub fn read<R: Read, T: DeserializeOwned>(reader: &mut R) -> Result<Option<T>> {
    let mut header = [0u8; 4];

    match reader.read_exact(&mut header) {
        Ok(()) => {}
        Err(error) if closed(&error) => return Ok(None),
        Err(error) => return Err(error).context("could not read a message header"),
    }

    let length = u32::from_le_bytes(header);

    if length > MAX_FRAME {
        bail!("a {length} byte message is over the limit");
    }

    let mut payload = vec![0u8; length as usize];

    reader
        .read_exact(&mut payload)
        .context("could not read a message")?;

    postcard::from_bytes(&payload)
        .map(Some)
        .context("could not decode a message")
}

fn closed(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::BrokenPipe
    )
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::time::Duration;

    use super::*;
    use crate::message::{AgentState, Response, Scroll};
    use crate::message::{Request, SessionId};
    use crate::screen;

    #[test]
    fn the_wire_format_is_pinned_to_the_protocol_version() {
        let pinned: Vec<(&str, Vec<u8>)> = vec![
            ("hello", encode(&Request::Hello { version: VERSION })),
            ("status", encode(&Request::Status)),
            ("shutdown", encode(&Request::Shutdown)),
            ("done", encode(&Response::Done)),
            (
                "screen request",
                encode(&Request::Screen {
                    id: SessionId(7),
                    since: 9,
                    wait: Duration::from_millis(250),
                }),
            ),
            (
                "scroll request",
                encode(&Request::Scroll {
                    id: SessionId(7),
                    how: Scroll::Up(11),
                }),
            ),
            (
                "agent request",
                encode(&Request::Agent {
                    id: SessionId(7),
                    state: Some(AgentState::Waiting),
                }),
            ),
            ("screen response", encode(&Response::Screen(sample()))),
            ("unchanged", encode(&Response::Unchanged)),
        ];

        let shape: Vec<(&str, usize, u8)> = pinned
            .iter()
            .map(|(what, bytes)| (*what, bytes.len(), bytes[4]))
            .collect();

        assert_eq!(
            shape,
            vec![
                ("hello", 6, 0),
                ("status", 5, 1),
                ("shutdown", 5, 2),
                ("done", 5, 0),
                ("screen request", 12, 7),
                ("scroll request", 8, 8),
                ("agent request", 8, 10),
                ("screen response", 41, 4),
                ("unchanged", 5, 5),
            ],
            "the wire format changed, so bump VERSION in this file: without that the handshake \
             lets a daemon still speaking the old format through, and the first reply it sends \
             fails to decode. Shutdown and Done must keep their bytes whatever else moves, \
             because muxlo daemon stop sends Shutdown without greeting first, which is the only \
             way it can end a daemon it cannot otherwise talk to"
        );
    }

    fn encode<T: Serialize>(value: &T) -> Vec<u8> {
        let mut out = Vec::new();

        write(&mut out, value).expect("it should encode");

        out
    }

    fn sample() -> screen::Screen {
        screen::Screen {
            size: screen::TerminalSize { rows: 1, cols: 2 },
            cells: vec![
                screen::Cell {
                    ch: 'a',
                    fg: screen::Color::Default,
                    bg: screen::Color::Indexed(3),
                    style: screen::Style::default(),
                },
                screen::Cell {
                    ch: 'b',
                    fg: screen::Color::Rgb(1, 2, 3),
                    bg: screen::Color::Default,
                    style: screen::Style::default(),
                },
            ],
            cursor: Some(screen::Cursor { row: 0, col: 1 }),
            app_cursor_keys: true,
            mouse: screen::Mouse::On {
                tracking: screen::Tracking::Buttons,
                encoding: screen::Encoding::Sgr,
            },
            revision: 5,
            offset: 6,
        }
    }

    #[test]
    fn messages_survive_a_round_trip() {
        let sent = vec![
            Request::Hello { version: VERSION },
            Request::Input {
                id: SessionId(7),
                bytes: b"ls -la\r".to_vec(),
            },
            Request::Shutdown,
        ];

        let mut wire = Vec::new();

        for request in &sent {
            write(&mut wire, request).expect("the message should encode");
        }

        let mut reader = Cursor::new(wire);
        let mut received = Vec::new();

        while let Some(request) = read::<_, Request>(&mut reader).expect("it should decode") {
            received.push(request);
        }

        assert_eq!(received, sent);
    }

    #[test]
    fn a_closed_stream_reads_as_no_message() {
        let mut reader = Cursor::new(Vec::new());

        let message: Option<Request> = read(&mut reader).expect("a clean close is not an error");

        assert_eq!(message, None);
    }

    #[test]
    fn an_oversized_header_is_refused_before_allocating() {
        let mut wire = (MAX_FRAME + 1).to_le_bytes().to_vec();
        wire.extend_from_slice(b"never read");

        let mut reader = Cursor::new(wire);

        assert!(read::<_, Request>(&mut reader).is_err());
    }

    #[test]
    fn a_truncated_payload_is_an_error() {
        let mut wire = Vec::new();
        write(&mut wire, &Request::Shutdown).expect("the message should encode");
        wire.pop();

        let mut reader = Cursor::new(wire);

        assert!(read::<_, Request>(&mut reader).is_err());
    }
}
