#[cfg(windows)]
#[path = "../codec.rs"]
#[allow(dead_code)]
mod codec;
#[cfg(windows)]
#[path = "../peer.rs"]
mod peer;

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::{self, ErrorKind, Write};
    use std::time::{Duration, Instant};

    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [command, port] if command == "send" => {
            peer::send(port.parse()?)?;
            println!("Sent 24 synthetic H.264 frames");
        }
        [command, port] if command == "verify" => {
            let listener = peer::listen(port.parse()?)?;
            listener.set_nonblocking(true)?;
            println!("LISTENING {}", listener.local_addr()?.port());
            io::stdout().flush()?;
            let deadline = Instant::now() + Duration::from_secs(15);
            let stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error)
                        if error.kind() == ErrorKind::WouldBlock && Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => return Err(error.into()),
                }
            };
            stream.set_nonblocking(false)?;
            let mut verified = 0;
            peer::receive(
                stream,
                |frame, _| {
                    verified = frame;
                    Ok(())
                },
                || false,
            )?;
            println!("Verified {verified} synthetic H.264 frames");
        }
        _ => return Err("Usage: zenden-peer send <port> | verify <port>".into()),
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The synthetic H.264 peer requires Windows Media Foundation.");
    std::process::exit(1);
}
