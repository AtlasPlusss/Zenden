use std::io::{self, Error, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

const VERSION: [u8; 4] = *b"ZDL1";
const HEADER_SIZE: usize = 24;
const FRAME_COUNT: u32 = 30;
const WIDTH: u16 = 320;
const HEIGHT: u16 = 180;
const SESSION_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq, Eq)]
struct Header {
    sequence: u32,
    elapsed_us: u64,
    width: u16,
    height: u16,
}

impl Header {
    fn payload_size(&self) -> io::Result<usize> {
        if !(1..=640).contains(&self.width) || !(1..=360).contains(&self.height) {
            return Err(invalid("Frame dimensions exceed the diagnostic limits"));
        }
        Ok(usize::from(self.width) * usize::from(self.height) * 4)
    }

    fn encode(&self) -> io::Result<[u8; HEADER_SIZE]> {
        let mut bytes = [0; HEADER_SIZE];
        bytes[..4].copy_from_slice(&VERSION);
        bytes[4..8].copy_from_slice(&self.sequence.to_be_bytes());
        bytes[8..16].copy_from_slice(&self.elapsed_us.to_be_bytes());
        bytes[16..18].copy_from_slice(&self.width.to_be_bytes());
        bytes[18..20].copy_from_slice(&self.height.to_be_bytes());
        bytes[20..24].copy_from_slice(&(self.payload_size()? as u32).to_be_bytes());
        Ok(bytes)
    }

    fn decode(bytes: [u8; HEADER_SIZE]) -> io::Result<Self> {
        if bytes[..4] != VERSION {
            return Err(invalid("Unsupported diagnostic frame header"));
        }
        let header = Self {
            sequence: u32::from_be_bytes(std::array::from_fn(|i| bytes[4 + i])),
            elapsed_us: u64::from_be_bytes(std::array::from_fn(|i| bytes[8 + i])),
            width: u16::from_be_bytes([bytes[16], bytes[17]]),
            height: u16::from_be_bytes([bytes[18], bytes[19]]),
        };
        let advertised_size = u32::from_be_bytes(std::array::from_fn(|i| bytes[20 + i]));
        if advertised_size as usize != header.payload_size()? {
            return Err(invalid(
                "Frame payload length does not match its dimensions",
            ));
        }
        Ok(header)
    }
}

fn invalid(message: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, message)
}

fn time_remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|duration| !duration.is_zero())
        .ok_or_else(|| Error::new(ErrorKind::TimedOut, "Loopback session deadline elapsed"))
}

fn read(stream: &mut TcpStream, buffer: &mut [u8], deadline: Instant) -> io::Result<usize> {
    loop {
        stream.set_read_timeout(Some(time_remaining(deadline)?))?;
        match stream.read(buffer) {
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            result => return result,
        }
    }
}

fn read_exact(stream: &mut TcpStream, mut buffer: &mut [u8], deadline: Instant) -> io::Result<()> {
    while !buffer.is_empty() {
        let count = read(stream, buffer, deadline)?;
        if count == 0 {
            return Err(Error::new(
                ErrorKind::UnexpectedEof,
                "Incomplete loopback frame",
            ));
        }
        buffer = &mut buffer[count..];
    }
    Ok(())
}

fn write_all(stream: &mut TcpStream, mut buffer: &[u8], deadline: Instant) -> io::Result<()> {
    while !buffer.is_empty() {
        stream.set_write_timeout(Some(time_remaining(deadline)?))?;
        match stream.write(buffer) {
            Ok(0) => return Err(Error::new(ErrorKind::WriteZero, "Loopback write stopped")),
            Ok(count) => buffer = &buffer[count..],
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn pixel(index: usize, header: &Header) -> [u8; 4] {
    let width = usize::from(header.width);
    [
        (index % width) as u8,
        (index / width) as u8,
        header.sequence as u8,
        255,
    ]
}

fn send(mut stream: TcpStream, start: Instant, deadline: Instant) -> io::Result<()> {
    let mut payload = vec![0; usize::from(WIDTH) * usize::from(HEIGHT) * 4];
    for sequence in 0..FRAME_COUNT {
        let header = Header {
            sequence,
            elapsed_us: start.elapsed().as_micros() as u64,
            width: WIDTH,
            height: HEIGHT,
        };
        for (index, bytes) in payload.chunks_exact_mut(4).enumerate() {
            bytes.copy_from_slice(&pixel(index, &header));
        }
        write_all(&mut stream, &header.encode()?, deadline)?;
        write_all(&mut stream, &payload, deadline)?;
    }
    stream.shutdown(Shutdown::Write)
}

fn receive(mut stream: TcpStream, deadline: Instant) -> io::Result<usize> {
    let mut previous_timestamp = 0;
    let mut payload = Vec::new();
    let mut total = 0;
    for sequence in 0..FRAME_COUNT {
        let mut bytes = [0; HEADER_SIZE];
        read_exact(&mut stream, &mut bytes, deadline)?;
        let header = Header::decode(bytes)?;
        if header.sequence != sequence || header.elapsed_us < previous_timestamp {
            return Err(invalid("Unexpected sequence number or timestamp"));
        }
        previous_timestamp = header.elapsed_us;
        payload.resize(header.payload_size()?, 0);
        read_exact(&mut stream, &mut payload, deadline)?;
        if !payload
            .chunks_exact(4)
            .enumerate()
            .all(|(index, bytes)| bytes == pixel(index, &header))
        {
            return Err(invalid(
                "Received pixels do not match the synthetic pattern",
            ));
        }
        total += payload.len();
    }
    if read(&mut stream, &mut [0], deadline)? != 0 {
        return Err(invalid("Unexpected bytes after the final frame"));
    }
    Ok(total)
}

fn sockets() -> io::Result<(TcpStream, TcpStream)> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let sender = TcpStream::connect_timeout(&listener.local_addr()?, SESSION_TIMEOUT)?;
    let (receiver, peer) = listener.accept()?;
    if peer != sender.local_addr()? {
        return Err(Error::new(
            ErrorKind::PermissionDenied,
            "Unexpected loopback peer",
        ));
    }
    Ok((sender, receiver))
}

fn round_trip() -> io::Result<(usize, Duration)> {
    let (sender, receiver) = sockets()?;
    let started = Instant::now();
    let deadline = started + SESSION_TIMEOUT;
    thread::scope(|scope| {
        let receiver = scope.spawn(move || receive(receiver, deadline));
        let sent = send(sender, started, deadline);
        let received = receiver
            .join()
            .map_err(|_| Error::other("Loopback receiver thread failed"))?;
        // A parser error is more useful than the resulting broken pipe on the sender.
        let bytes = match received {
            Err(error) if error.kind() == ErrorKind::InvalidData => return Err(error),
            result => {
                sent?;
                result?
            }
        };
        Ok((bytes, started.elapsed()))
    })
}

fn main() -> io::Result<()> {
    let (bytes, elapsed) = round_trip()?;
    println!(
        "Loopback passed: {FRAME_COUNT} synthetic {WIDTH}x{HEIGHT} BGRA8 frames, {bytes} payload bytes, {:.1} ms total",
        elapsed.as_secs_f64() * 1000.0,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_frames_round_trip_over_tcp() {
        let (bytes, _) = round_trip().unwrap();
        assert_eq!(
            bytes,
            FRAME_COUNT as usize * WIDTH as usize * HEIGHT as usize * 4
        );
    }

    #[test]
    fn invalid_lengths_and_dimensions_are_rejected_before_payload_read() {
        let header = Header {
            sequence: 0,
            elapsed_us: 0,
            width: WIDTH,
            height: HEIGHT,
        };
        let mut invalid_length = header.encode().unwrap();
        invalid_length[20..24].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(
            Header::decode(invalid_length).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        let mut invalid_dimensions = header.encode().unwrap();
        invalid_dimensions[16..18].copy_from_slice(&0u16.to_be_bytes());
        assert_eq!(
            Header::decode(invalid_dimensions).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
    }

    #[test]
    fn disconnect_during_payload_fails_the_session() {
        let (mut sender, receiver) = sockets().unwrap();
        let header = Header {
            sequence: 0,
            elapsed_us: 0,
            width: 20,
            height: 10,
        };
        sender.write_all(&header.encode().unwrap()).unwrap();
        sender.write_all(&[0; 12]).unwrap();
        sender.shutdown(Shutdown::Write).unwrap();
        assert_eq!(
            receive(receiver, Instant::now() + SESSION_TIMEOUT)
                .unwrap_err()
                .kind(),
            ErrorKind::UnexpectedEof
        );
    }
}
