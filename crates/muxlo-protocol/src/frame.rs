use std::io::{ErrorKind, Read, Write};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde::de::DeserializeOwned;

pub const VERSION: u16 = 1;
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

    use super::*;
    use crate::message::{Request, SessionId};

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
