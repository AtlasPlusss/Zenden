use crate::codec::{Settings, StreamDecoder, convert_nv12};
use crate::preview::{HEIGHT, Image, WIDTH};
use std::io::{self, ErrorKind, Read, Write};

pub(crate) const SETTINGS: Settings = Settings {
    width: WIDTH,
    height: HEIGHT,
    fps: 8,
    bitrate: 900_000,
    low_latency: true,
};

pub(crate) const MAX_FRAME: usize = 256 * 1024;
const MAGIC: [u8; 4] = *b"ZDP1";

pub(crate) fn write_frame(
    writer: &mut impl Write,
    sequence: u64,
    bytes: &[u8],
    max_frame: usize,
) -> io::Result<()> {
    if !(1..=max_frame).contains(&bytes.len()) {
        return Err(bad_frame(
            "Encoded frame size is outside the private pipe limit",
        ));
    }
    write_header(writer, sequence, bytes.len() as u32)?;
    writer.write_all(bytes)
}

pub(crate) fn write_heartbeat(writer: &mut impl Write, sequence: u64) -> io::Result<()> {
    write_header(writer, sequence, 0)
}

fn write_header(writer: &mut impl Write, sequence: u64, length: u32) -> io::Result<()> {
    let mut header = [0; 16];
    header[..4].copy_from_slice(&MAGIC);
    header[4..12].copy_from_slice(&sequence.to_be_bytes());
    header[12..].copy_from_slice(&length.to_be_bytes());
    writer.write_all(&header)
}

fn read_frame(reader: &mut impl Read, sequence: u64, bytes: &mut Vec<u8>) -> io::Result<bool> {
    match read_record(reader, sequence, bytes, MAX_FRAME, false)? {
        Some(Record::Video(size)) if size > 0 => Ok(true),
        Some(_) => Err(bad_frame("Invalid private pipe frame header")),
        None => Ok(false),
    }
}

pub(crate) enum Record {
    Video(usize),
    Format([u8; 8]),
}

pub(crate) fn read_record(
    reader: &mut impl Read,
    sequence: u64,
    bytes: &mut Vec<u8>,
    max_frame: usize,
    resizes: bool,
) -> io::Result<Option<Record>> {
    let mut header = [0; 16];
    // EOF at a record boundary is normal. EOF in the rest of the record is an error.
    loop {
        match reader.read(&mut header[..1]) {
            Ok(0) => return Ok(None),
            Ok(_) => break,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    reader.read_exact(&mut header[1..])?;
    let received_sequence = u64::from_be_bytes(std::array::from_fn(|i| header[4 + i]));
    let len = u32::from_be_bytes(std::array::from_fn(|i| header[12 + i])) as usize;
    if received_sequence != sequence {
        return Err(bad_frame("Invalid private pipe frame sequence"));
    }
    match &header[..4] {
        b"ZDR1" if resizes && len == 8 => {
            let mut dimensions = [0; 8];
            reader.read_exact(&mut dimensions)?;
            Ok(Some(Record::Format(dimensions)))
        }
        magic if magic == MAGIC && len <= max_frame => {
            bytes.resize(len, 0);
            reader.read_exact(bytes)?;
            Ok(Some(Record::Video(len)))
        }
        _ => Err(bad_frame("Invalid private pipe frame header")),
    }
}

pub(crate) fn receive(
    mut reader: impl Read,
    mut present: impl FnMut(u64, Image) -> io::Result<()>,
) -> io::Result<()> {
    let mut decoder = StreamDecoder::new(SETTINGS).map_err(io::Error::other)?;
    let mut sequence = 0;
    let mut bytes = Vec::new();
    while read_frame(&mut reader, sequence, &mut bytes)? {
        let timestamp = timestamp(sequence, SETTINGS)?;
        let nv12 = decoder.push(&bytes, timestamp).map_err(io::Error::other)?;
        sequence += 1;
        present(
            sequence,
            Image {
                width: WIDTH,
                height: HEIGHT,
                pixels: convert_nv12::<WIDTH, HEIGHT>(nv12),
            },
        )?;
    }
    Ok(())
}

pub(crate) fn timestamp(sequence: u64, settings: Settings) -> io::Result<i64> {
    i64::try_from(sequence)
        .ok()
        .and_then(|frame| frame.checked_mul(settings.ticks()))
        .ok_or_else(|| bad_frame("Private pipe timestamp overflow"))
}

fn bad_frame(message: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{StreamEncoder, convert_bgra};

    #[test]
    fn media_foundation_sends_a_frame_through_an_anonymous_pipe() -> io::Result<()> {
        let (reader, mut writer) = io::pipe()?;
        let tx = std::thread::spawn(move || -> io::Result<()> {
            let mut encoder = StreamEncoder::new(SETTINGS).map_err(io::Error::other)?;
            let mut bgra = vec![0; WIDTH * HEIGHT * 4];
            for pixel in bgra.chunks_exact_mut(4) {
                pixel.copy_from_slice(&[40, 90, 170, 255]);
            }
            let mut nv12 = vec![0; WIDTH * HEIGHT * 3 / 2];
            convert_bgra::<WIDTH, HEIGHT>(&bgra, &mut nv12);
            let unit = encoder
                .push(&nv12, 0, MAX_FRAME)
                .map_err(io::Error::other)?;
            write_frame(&mut writer, 0, &unit, MAX_FRAME)
        });
        let mut count = 0;
        receive(reader, |sequence, image| {
            assert_eq!(sequence, 1);
            assert!(
                image.pixels[..3]
                    .iter()
                    .zip([40, 90, 170])
                    .all(|(&a, b)| a.abs_diff(b) < 12)
            );
            count += 1;
            Ok(())
        })?;
        tx.join().unwrap()?;
        assert_eq!(count, 1);
        Ok(())
    }

    #[test]
    fn format_record_requires_negotiation_and_preserves_video_sequence() -> io::Result<()> {
        let mut packet = Vec::new();
        packet.extend_from_slice(b"ZDR1");
        packet.extend_from_slice(&7u64.to_be_bytes());
        packet.extend_from_slice(&8u32.to_be_bytes());
        let dimensions = [0, 0, 2, 208, 0, 0, 5, 0];
        packet.extend_from_slice(&dimensions);
        write_frame(&mut packet, 7, &[1, 2], MAX_FRAME)?;

        let mut bytes = Vec::new();
        assert!(read_record(&mut &packet[..], 7, &mut bytes, MAX_FRAME, false).is_err());
        let mut reader = &packet[..];
        assert!(matches!(
            read_record(&mut reader, 7, &mut bytes, MAX_FRAME, true)?,
            Some(Record::Format(size)) if size == dimensions
        ));
        assert!(matches!(
            read_record(&mut reader, 7, &mut bytes, MAX_FRAME, true)?,
            Some(Record::Video(2))
        ));
        assert_eq!(bytes, [1, 2]);
        Ok(())
    }

    #[test]
    fn pipe_distinguishes_clean_eof_from_an_invalid_or_truncated_frame() {
        let mut buffer = Vec::new();
        assert!(!read_frame(&mut &[][..], 0, &mut buffer).unwrap());
        let mut packet = Vec::new();
        write_frame(&mut packet, 0, &[1, 2], MAX_FRAME).unwrap();
        assert_eq!(
            read_frame(&mut &packet[..17], 0, &mut buffer)
                .unwrap_err()
                .kind(),
            ErrorKind::UnexpectedEof
        );
        let capacity = buffer.capacity();
        packet[12..16].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(
            read_frame(&mut &packet[..], 0, &mut buffer)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(buffer.capacity(), capacity);
    }
}
