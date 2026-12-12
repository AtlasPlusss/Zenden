use crate::preview::Image;
use crate::{peer, private_pipe};
use std::io::{self, ErrorKind};
use std::os::windows::io::{AsHandle, AsRawHandle};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::Duration;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};

#[derive(Default)]
pub(crate) struct Update {
    pub(crate) status: Option<String>,
    pub(crate) frame: Option<Image>,
    pub(crate) clear: bool,
    pub(crate) finished: bool,
}

pub(crate) struct Receiver {
    stop: Arc<AtomicBool>,
    update: Arc<Mutex<Update>>,
    pub(crate) waiting: String,
}

impl Receiver {
    pub(crate) fn start(port: u16) -> io::Result<Self> {
        let listener = peer::listen(port)?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let waiting = format!("Listening at 127.0.0.1:{port} for synthetic H.264");
        let stop = Arc::new(AtomicBool::new(false));
        let update = Arc::new(Mutex::new(Update::default()));
        let cancel = Arc::clone(&stop);
        let slot = Arc::clone(&update);
        let ready = waiting.clone();
        thread::Builder::new()
            .name("zenden-receiver".into())
            .spawn(move || {
                let stopped = || cancel.load(Ordering::Relaxed);
                let waiting = ready;
                while !stopped() {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            if let Ok(mut next) = slot.lock() {
                                *next = Update {
                                    status: Some("Sender connected".into()),
                                    clear: true,
                                    frame: None,
                                    ..Default::default()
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
                                    ..Default::default()
                                };
                            }
                            break;
                        }
                    }
                }
            })?;
        Ok(Self {
            stop,
            update,
            waiting,
        })
    }

    pub(crate) fn from_pipe() -> io::Result<Self> {
        let input = io::stdin();
        let handle = input.as_handle();
        // The borrowed standard input handle is valid for this synchronous query.
        if unsafe { GetFileType(HANDLE(handle.as_raw_handle())) } != FILE_TYPE_PIPE {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "Private receiver requires a pipe",
            ));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&stop);
        let update = Arc::new(Mutex::new(Update::default()));
        let slot = Arc::clone(&update);
        thread::Builder::new()
            .name("zenden-private-receiver".into())
            .spawn(move || {
                let _ = private_pipe::receive(input.lock(), |sequence, image| {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(io::Error::new(ErrorKind::Interrupted, "Receiver stopped"));
                    }
                    let mut next = slot
                        .lock()
                        .map_err(|_| io::Error::other("Receiver preview queue failed"))?;
                    next.status = Some(format!("Private H.264 stream · frame {sequence}"));
                    next.frame = Some(image);
                    Ok(())
                });
                // EOF or invalid input closes this session and discards its last pixels.
                if let Ok(mut next) = slot.lock() {
                    *next = Update {
                        clear: true,
                        finished: true,
                        ..Default::default()
                    };
                }
            })?;
        Ok(Self {
            stop,
            update,
            waiting: "Waiting for the selected source · private H.264".into(),
        })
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
