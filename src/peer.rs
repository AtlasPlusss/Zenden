use crate::codec::{Settings, StreamDecoder, StreamEncoder, convert_bgra, convert_nv12, luma};
use std::io::{self, Error, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

pub(crate) const WIDTH: usize = 448;
pub(crate) const HEIGHT: usize = 256;
const FPS: u32 = 8;
const FRAMES: u32 = 24;
const SETTINGS: Settings = Settings {
    width: WIDTH,
    height: HEIGHT,
    fps: FPS,
    bitrate: 900_000,
    low_latency: true,
};
const MAGIC: [u8; 4] = *b"ZDS1";
const MAX_UNIT: usize = 256 * 1024;
const DEADLINE: Duration = Duration::from_secs(9);

pub(crate) fn listen(port: u16) -> io::Result<TcpListener> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port))
}

pub(crate) fn send(port: u16) -> io::Result<()> {
    if port == 0 {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "Sender needs an explicit nonzero port",
        ));
    }
    let mut encoder = StreamEncoder::new(SETTINGS).map_err(io::Error::other)?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(2))?;
    stream.set_nodelay(true)?;
    let start = Instant::now();
    let deadline = start + DEADLINE;
    let mut bgra = vec![0; WIDTH * HEIGHT * 4];
    let mut nv12 = vec![0; WIDTH * HEIGHT * 3 / 2];
    for sequence in 0..FRAMES {
        let scheduled = start + Duration::from_millis(125 * u64::from(sequence));
        std::thread::sleep(scheduled.saturating_duration_since(Instant::now()));
        for (index, pixel) in bgra.chunks_exact_mut(4).enumerate() {
            pixel.copy_from_slice(&pattern(index % WIDTH, index / WIDTH, sequence));
        }
        convert_bgra::<WIDTH, HEIGHT>(&bgra, &mut nv12);
        let timestamp = i64::from(sequence) * SETTINGS.ticks();
        let unit = encoder
            .push(&nv12, timestamp, MAX_UNIT)
            .map_err(io::Error::other)?;
        let mut header = [0; 12];
        header[..4].copy_from_slice(&MAGIC);
        header[4..8].copy_from_slice(&sequence.to_be_bytes());
        header[8..].copy_from_slice(&(unit.len() as u32).to_be_bytes());
        write_until(&mut stream, &header, deadline)?;
        write_until(&mut stream, &unit, deadline)?;
    }
    stream.shutdown(Shutdown::Write)
}

pub(crate) fn receive(
    mut stream: TcpStream,
    mut present: impl FnMut(u32, Vec<u8>) -> io::Result<()>,
    cancelled: impl Fn() -> bool,
) -> io::Result<()> {
    let deadline = Instant::now() + DEADLINE;
    let mut decoder = StreamDecoder::new(SETTINGS).map_err(io::Error::other)?;
    let mut unit = Vec::new();
    for sequence in 0..FRAMES {
        let mut header = [0; 12];
        read_until(&mut stream, &mut header, deadline, &cancelled)?;
        let len = parse_header(header, sequence)?;
        unit.resize(len, 0);
        read_until(&mut stream, &mut unit, deadline, &cancelled)?;
        let decoded = decoder
            .push(&unit, i64::from(sequence) * SETTINGS.ticks())
            .map_err(io::Error::other)?;
        verify_pattern(decoded, sequence)?;
        present(sequence + 1, convert_nv12::<WIDTH, HEIGHT>(decoded))?;
    }
    if read_some(&mut stream, &mut [0], deadline, &cancelled)? != 0 {
        return Err(invalid("Unexpected bytes after the final frame"));
    }
    Ok(())
}

fn parse_header(header: [u8; 12], expected: u32) -> io::Result<usize> {
    let [a, b, c, version, s0, s1, s2, s3, n0, n1, n2, n3] = header;
    let length = u32::from_be_bytes([n0, n1, n2, n3]) as usize;
    if [a, b, c, version] != MAGIC || u32::from_be_bytes([s0, s1, s2, s3]) != expected {
        return Err(invalid("Unexpected diagnostic version or sequence"));
    }
    if !(1..=MAX_UNIT).contains(&length) {
        return Err(invalid("Encoded frame size exceeds the diagnostic limit"));
    }
    Ok(length)
}

fn pattern(x: usize, y: usize, sequence: u32) -> [u8; 4] {
    let column = (x / 32 + sequence as usize) % 8;
    [
        (column * 27) as u8,
        (y / 32 * 29) as u8,
        (220 - column * 23) as u8,
        255,
    ]
}

fn verify_pattern(nv12: &[u8], sequence: u32) -> io::Result<()> {
    for y in (16..HEIGHT).step_by(32) {
        for x in (16..WIDTH).step_by(32) {
            if nv12[y * WIDTH + x].abs_diff(luma(pattern(x, y, sequence))) > 16 {
                return Err(invalid("Decoded frame differs from the synthetic source"));
            }
        }
    }
    Ok(())
}

fn invalid(message: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, message)
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|time| !time.is_zero())
        .ok_or_else(|| Error::new(ErrorKind::TimedOut, "Synthetic session deadline expired"))
}

fn read_some(
    stream: &mut TcpStream,
    buffer: &mut [u8],
    deadline: Instant,
    cancelled: &impl Fn() -> bool,
) -> io::Result<usize> {
    loop {
        if cancelled() {
            return Err(Error::new(ErrorKind::Interrupted, "Receiver stopped"));
        }
        stream.set_read_timeout(Some(remaining(deadline)?.min(Duration::from_millis(100))))?;
        match stream.read(buffer) {
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::Interrupted | ErrorKind::WouldBlock | ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            result => return result,
        }
    }
}

fn read_until(
    stream: &mut TcpStream,
    mut buffer: &mut [u8],
    deadline: Instant,
    cancelled: &impl Fn() -> bool,
) -> io::Result<()> {
    while !buffer.is_empty() {
        let read = read_some(stream, buffer, deadline, cancelled)?;
        if read == 0 {
            return Err(Error::new(
                ErrorKind::UnexpectedEof,
                "Sender disconnected before completing the sequence",
            ));
        }
        buffer = &mut buffer[read..];
    }
    Ok(())
}

fn write_until(stream: &mut TcpStream, mut bytes: &[u8], deadline: Instant) -> io::Result<()> {
    while !bytes.is_empty() {
        stream.set_write_timeout(Some(remaining(deadline)?))?;
        match stream.write(bytes) {
            Ok(0) => {
                return Err(Error::new(
                    ErrorKind::WriteZero,
                    "Sender socket stopped writing",
                ));
            }
            Ok(count) => bytes = &bytes[count..],
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_bad_lengths_versions_and_out_of_order_frames() {
        let mut header = *b"ZDS1\0\0\0\0\0\0\0\x01";
        assert_eq!(parse_header(header, 0).unwrap(), 1);
        assert!(parse_header(header, 1).is_err());
        header[8..].copy_from_slice(&(MAX_UNIT as u32 + 1).to_be_bytes());
        assert!(parse_header(header, 0).is_err());
        header[8..].copy_from_slice(&1u32.to_be_bytes());
        header[3] = b'2';
        assert!(parse_header(header, 0).is_err());
    }
}
