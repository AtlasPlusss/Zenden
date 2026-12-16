use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pairing {
    pub address: Ipv4Addr,
    pub pin: [u8; 32],
    pub key: [u8; 16],
}

pub(crate) fn local_address(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

impl Pairing {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.trim().split('/');
        if parts.next()? != "zenden1" {
            return None;
        }
        let address = parts.next()?.parse().ok().filter(|ip| local_address(*ip))?;
        let pin = hex(parts.next()?)?;
        let key = hex(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self { address, pin, key })
    }
}

fn hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != 2 * N {
        return None;
    }
    let mut data = [0; N];
    for (byte, pair) in data.iter_mut().zip(text.as_bytes().chunks_exact(2)) {
        if !pair.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(data)
}

pub(crate) enum Link {
    Usb(crate::android_adb::Forward),
    Wifi,
}
impl Link {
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

pub(crate) struct Stream(native_tls::TlsStream<TcpStream>);
impl Stream {
    pub fn connect(pairing: Pairing, timeout: std::time::Duration) -> io::Result<Self> {
        let socket =
            TcpStream::connect_timeout(&SocketAddrV4::new(pairing.address, 7802).into(), timeout)
                .map_err(|error| {
                io::Error::new(
                    error.kind(),
                    "Android no responde por Wi-Fi. Revisa la red y vuelve a generar el código.",
                )
            })?;
        socket.set_read_timeout(Some(timeout))?;
        socket.set_write_timeout(Some(timeout))?;
        socket.set_nodelay(true)?;
        let fail = |_| io::Error::other("No se pudo establecer TLS con Android.");
        // Accept the self-issued leaf only when its exact SHA-256 matches the
        // code entered by the user. Send no pairing proof or video beforehand.
        let tls = native_tls::TlsConnector::builder()
            .min_protocol_version(Some(native_tls::Protocol::Tlsv12))
            .danger_accept_invalid_certs(true)
            .danger_accept_invalid_hostnames(true)
            .build()
            .map_err(fail)?;
        let stream = tls
            .connect(&pairing.address.to_string(), socket)
            .map_err(|_| {
                io::Error::other("No se pudo conectar por Wi-Fi. Abre el modo Wi-Fi en Android.")
            })?;
        let cert = stream
            .peer_certificate()
            .map_err(fail)?
            .ok_or_else(|| io::Error::other("Android no presentó su certificado."))?;
        let der = cert.to_der().map_err(fail)?;
        use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
        let mut pin = [0; 32];
        // The CNG SHA-256 pseudo-handle has no ownership and writes to this buffer.
        unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, &der, &mut pin).ok() }
            .map_err(io::Error::other)?;
        if pin != pairing.pin {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "El certificado no coincide. Usa el código mostrado por Android.",
            ));
        }
        Ok(Self(stream))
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
    fn pairing_accepts_only_local_addresses_and_exact_fields() {
        let code = format!(
            "zenden1/192.168.1.3/{}/{}",
            "ab".repeat(32),
            "cd".repeat(16)
        );
        let pairing = Pairing::parse(&code).unwrap();
        assert_eq!(pairing.pin, [0xab; 32]);
        assert_eq!(pairing.key, [0xcd; 16]);
        assert!(Pairing::parse(&code.replace("192.168.1.3", "1.1.1.1")).is_none());
        assert!(Pairing::parse(&code.replace("192.168.1.3", "127.0.0.1")).is_none());
        assert!(Pairing::parse(&(code + "/extra")).is_none());
    }
}
