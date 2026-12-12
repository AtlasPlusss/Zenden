use crate::peer;
use crate::preview::Image;
use std::io::{self, ErrorKind};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::Duration;

#[derive(Default)]
pub(crate) struct Update {
    pub(crate) status: Option<String>,
    pub(crate) frame: Option<Image>,
    pub(crate) clear: bool,
}

pub(crate) struct Receiver {
    stop: Arc<AtomicBool>,
    update: Arc<Mutex<Update>>,
    pub(crate) port: u16,
}

impl Receiver {
    pub(crate) fn start(port: u16) -> io::Result<Self> {
        let listener = peer::listen(port)?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let update = Arc::new(Mutex::new(Update::default()));
        let cancel = Arc::clone(&stop);
        let slot = Arc::clone(&update);
        thread::Builder::new()
            .name("zenden-receiver".into())
            .spawn(move || {
                let stopped = || cancel.load(Ordering::Relaxed);
                let waiting = format!("Listening at 127.0.0.1:{port} for synthetic H.264");
                while !stopped() {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            if let Ok(mut next) = slot.lock() {
                                *next = Update {
                                    status: Some("Sender connected".into()),
                                    clear: true,
                                    frame: None,
                                };
                            }
                            let result = stream.set_nonblocking(false).and_then(|()| {
                                peer::receive(
                                    stream,
                                    |sequence, pixels| {
                                        let mut next = slot.lock().map_err(|_| {
                                            io::Error::other("Receiver preview queue failed")
                                        })?;
                                        next.status = Some(format!(
                                            "Receiving synthetic H.264 · frame {sequence}"
                                        ));
                                        next.frame = Some(Image {
                                            width: peer::WIDTH,
                                            height: peer::HEIGHT,
                                            pixels,
                                        });
                                        Ok(())
                                    },
                                    stopped,
                                )
                            });
                            if stopped() {
                                break;
                            }
                            if let Ok(mut next) = slot.lock() {
                                if result.is_ok() {
                                    next.status = Some(format!("Verified 24 frames. {waiting}"));
                                } else {
                                    next.status = Some(format!("Session ended early. {waiting}"));
                                    next.frame = None;
                                    next.clear = true;
                                }
                            }
                        }
                        Err(error) if error.kind() == ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(30))
                        }
                        Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                        Err(_) => {
                            if let Ok(mut next) = slot.lock() {
                                *next = Update {
                                    status: Some("The loopback listener stopped".into()),
                                    clear: true,
                                    frame: None,
                                };
                            }
                            break;
                        }
                    }
                }
            })?;
        Ok(Self { stop, update, port })
    }

    pub(crate) fn poll(&self) -> Update {
        self.update.lock().map_or_else(
            |_| Update::default(),
            |mut update| std::mem::take(&mut *update),
        )
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
