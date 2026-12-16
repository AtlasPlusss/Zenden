use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pairing {
    pub address: Ipv4Addr,
    pub pin: [u8; 32],
    pub key: [u8; 16],
}

pub(crate) fn local_address(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

pub(crate) struct WifiDevice {
    pub address: Ipv4Addr,
    pub label: String,
}

pub(crate) enum WifiEvent {
    Compare(String),
    Paired(io::Result<Pairing>),
}

pub(crate) fn discover() -> io::Result<Vec<WifiDevice>> {
    use std::net::{SocketAddr, UdpSocket};
    use std::time::{Duration, Instant};
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.set_broadcast(true)?;
    let mut request = *b"ZDD1........";
    random(&mut request[4..])?;
    let mut expected = request;
    expected[..4].copy_from_slice(b"ZDO1");
    let started = Instant::now();
    let duration = Duration::from_millis(1100);
    let mut devices: Vec<WifiDevice> = Vec::new();
    socket.send_to(&request, (Ipv4Addr::BROADCAST, 7803))?;
    let mut buf = [0; 128];
    while devices.len() < 12 {
        let left = duration.saturating_sub(started.elapsed());
        if left.is_zero() {
            break;
        }
        socket.set_read_timeout(Some(left))?;
        match socket.recv_from(&mut buf) {
            Ok((n, SocketAddr::V4(peer)))
                if peer.port() == 7803
                    && local_address(*peer.ip())
                    && n >= 12
                    && buf[..12] == expected =>
            {
                if !devices.iter().any(|device| &device.address == peer.ip()) {
                    let label = std::str::from_utf8(&buf[12..n])
                        .unwrap_or_default()
                        .chars()
                        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
                        .take(35)
                        .collect();
                    devices.push(WifiDevice {
                        address: *peer.ip(),
                        label,
                    });
                }
            }
            Ok(_) => (),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                break;
            }
            Err(error) => return Err(error),
        }
    }
    devices.sort_by_key(|device| device.address);
    Ok(devices)
}

pub(crate) fn request(address: Ipv4Addr, compare: impl FnOnce(String)) -> io::Result<Pairing> {
    use std::time::Duration;
    let (mut stream, pin) = Stream::open(address, Duration::from_secs(5))?;
    let mut nonce = [0; 32];
    random(&mut nonce)?;
    compare(comparison(pin, nonce)?);
    stream.write_all(b"ZPW1")?;
    stream.write_all(&nonce)?;
    stream.flush()?;
    stream.0.get_mut().read_timeout = Duration::from_secs(35);
    let mut response = [0; 1];
    stream.read_exact(&mut response)?;
    if response != [1] {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Android rechazó la solicitud o esta caducó.",
        ));
    }
    let mut key = [0; 16];
    stream.read_exact(&mut key)?;
    Ok(Pairing { address, pin, key })
}

fn random(bytes: &mut [u8]) -> io::Result<()> {
    use windows::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    // System-preferred RNG, with no provider handle and a valid output slice.
    unsafe { BCryptGenRandom(None, bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok() }
        .map_err(io::Error::other)
}

fn sha256(bytes: &[u8]) -> io::Result<[u8; 32]> {
    use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    let mut digest = [0; 32];
    // The CNG SHA-256 pseudo-handle has no ownership and writes to this buffer.
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut digest).ok() }
        .map_err(io::Error::other)?;
    Ok(digest)
}

fn comparison(pin: [u8; 32], nonce: [u8; 32]) -> io::Result<String> {
    let digest = sha256(&[b"Zenden Wi-Fi approval v1".as_slice(), &pin, &nonce].concat())?;
    Ok(digest[..8]
        .chunks_exact(2)
        .map(|pair| format!("{:02X}{:02X}", pair[0], pair[1]))
        .collect::<Vec<_>>()
        .join(" "))
}

pub(crate) enum Link {
    Usb(crate::android_adb::Forward),
    Wifi,
}
impl Link {
    pub fn is_wifi(&self) -> bool {
        matches!(self, Self::Wifi)
    }
    pub fn target(
        &self,
        slot: u32,
        pairing: Option<Pairing>,
    ) -> windows::core::Result<crate::android_usb::Target> {
        match self {
            Self::Usb(forward) => Ok(crate::android_usb::Target::automatic(
                forward.port,
                slot,
                forward.pairing()?,
            )),
            Self::Wifi => pairing
                .map(|p| crate::android_usb::Target::wifi(slot, p))
                .ok_or_else(|| {
                    windows::core::Error::from_hresult(windows::Win32::Foundation::E_INVALIDARG)
                }),
        }
    }
}

pub(crate) struct SocketCancellation(Arc<AtomicBool>);

impl SocketCancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub(crate) struct CancellableSocket {
    socket: TcpStream,
    cancelled: Arc<AtomicBool>,
    read_timeout: std::time::Duration,
    write_timeout: std::time::Duration,
}

impl CancellableSocket {
    pub fn new(socket: TcpStream, timeout: std::time::Duration) -> io::Result<Self> {
        // Winsock shutdown need not release an already blocked read. Keep each
        // syscall bounded while preserving the overall timeout for TLS I/O.
        let poll = std::time::Duration::from_millis(250).min(timeout);
        socket.set_read_timeout(Some(poll))?;
        socket.set_write_timeout(Some(poll))?;
        Ok(Self {
            socket,
            cancelled: Arc::new(AtomicBool::new(false)),
            read_timeout: timeout,
            write_timeout: timeout,
        })
    }

    pub fn cancellation(&self) -> SocketCancellation {
        SocketCancellation(Arc::clone(&self.cancelled))
    }

    fn io<T>(
        &self,
        timeout: std::time::Duration,
        mut operation: impl FnMut(&TcpStream) -> io::Result<T>,
    ) -> io::Result<T> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if self.cancelled.load(Ordering::Relaxed) {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "Wi-Fi video stopped",
                ));
            }
            match operation(&self.socket) {
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) && std::time::Instant::now() < deadline => {}
                result => return result,
            }
        }
    }
}

impl Read for CancellableSocket {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.io(self.read_timeout, |mut socket| socket.read(bytes))
    }
}

impl Write for CancellableSocket {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.io(self.write_timeout, |mut socket| socket.write(bytes))
    }

    fn flush(&mut self) -> io::Result<()> {
        (&self.socket).flush()
    }
}

pub(crate) struct Stream(native_tls::TlsStream<CancellableSocket>);
impl Stream {
    pub fn cancellation(&self) -> SocketCancellation {
        self.0.get_ref().cancellation()
    }
    pub fn connect(pairing: Pairing, timeout: std::time::Duration) -> io::Result<Self> {
        let (stream, pin) = Self::open(pairing.address, timeout)?;
        if pin != pairing.pin {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Cambió el certificado de Android. Vuelve a emparejar.",
            ));
        }
        Ok(stream)
    }

    fn open(address: Ipv4Addr, timeout: std::time::Duration) -> io::Result<(Self, [u8; 32])> {
        if !local_address(address) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Solo se admiten direcciones locales.",
            ));
        }
        let socket = TcpStream::connect_timeout(&SocketAddrV4::new(address, 7802).into(), timeout)
            .map_err(|error| {
                io::Error::new(
                    error.kind(),
                    "Android no responde por Wi-Fi. Abre Wi-Fi local en Android y vuelve a vincular.",
                )
            })?;
        socket.set_nodelay(true)?;
        let socket = CancellableSocket::new(socket, timeout)?;
        let fail = |_| io::Error::other("No se pudo establecer TLS con Android.");
        // The caller verifies the leaf pin or obtains interactive approval before any secret or video.
        let tls = native_tls::TlsConnector::builder()
            .min_protocol_version(Some(native_tls::Protocol::Tlsv12))
            .danger_accept_invalid_certs(true)
            .danger_accept_invalid_hostnames(true)
            .build()
            .map_err(fail)?;
        let stream = tls.connect(&address.to_string(), socket).map_err(|_| {
            io::Error::other("No se pudo conectar por Wi-Fi. Abre el modo Wi-Fi en Android.")
        })?;
        let cert = stream
            .peer_certificate()
            .map_err(fail)?
            .ok_or_else(|| io::Error::other("Android no presentó su certificado."))?;
        let der = cert.to_der().map_err(fail)?;
        Ok((Self(stream), sha256(&der)?))
    }
}
impl Read for Stream {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.0.read(b)
    }
}
impl Write for Stream {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wifi_peer_must_be_local() {
        assert!(local_address(Ipv4Addr::new(192, 168, 1, 3)));
        assert!(!local_address(Ipv4Addr::LOCALHOST));
        assert!(!local_address(Ipv4Addr::new(1, 1, 1, 1)));
    }
    #[test]
    fn comparison_is_bound_to_both_nonce_and_certificate() {
        let code = comparison([1; 32], [2; 32]).unwrap();
        assert_eq!(code.len(), 19);
        assert_ne!(code, comparison([1; 32], [3; 32]).unwrap());
        assert_ne!(code, comparison([0; 32], [2; 32]).unwrap());
    }
}
