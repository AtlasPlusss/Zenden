use crate::{codec::Settings, preview::Profile};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;
use windows::Win32::Foundation::{E_ACCESSDENIED, E_INVALIDARG};
use windows::Win32::Security::Cryptography::{
    BCRYPT_HMAC_SHA256_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom, BCryptHash,
};
use windows::core::{Error, Result};

pub(crate) const HD_WIDTH: usize = 1280;
pub(crate) const HD_HEIGHT: usize = 720;
pub(crate) const HD_SETTINGS: Settings = Settings {
    width: HD_WIDTH,
    height: HD_HEIGHT,
    fps: 15,
    bitrate: 5_000_000,
    low_latency: true,
};
pub(crate) const SMOOTH_SETTINGS: Settings = Settings {
    fps: 30,
    bitrate: 6_000_000,
    ..HD_SETTINGS
};

#[derive(Clone, Copy)]
enum Session {
    Legacy,
    Hd,
    Smooth,
    Phone,
    PhoneResize,
}
pub(crate) const HD_MAX_FRAME: usize = 512 * 1024;

#[derive(Clone, Copy)]
pub(crate) struct Target {
    port: u16,
    key: [u8; 16],
    pub(crate) slot: u8,
    session: Session,
    capabilities: u8,
}

impl Target {
    pub(crate) fn automatic(
        port: u16,
        slot: u8,
        (key, hd, capabilities): ([u8; 16], bool, u8),
    ) -> Self {
        let session = if hd { Session::Hd } else { Session::Legacy };
        Self {
            port,
            slot,
            key,
            session,
            capabilities,
        }
    }

    pub(crate) fn smooth(mut self, requested: bool) -> Self {
        if requested && self.capabilities & 1 != 0 {
            self.session = Session::Smooth;
        }
        self
    }

    pub(crate) fn phone(mut self) -> Result<Self> {
        if self.capabilities & 2 == 0 {
            return Err(Error::new(
                E_INVALIDARG,
                "En Android, toca Compartir con PC y acepta el permiso.",
            ));
        }
        self.session = if self.capabilities & 4 != 0 {
            Session::PhoneResize
        } else {
            Session::Phone
        };
        Ok(self)
    }

    pub(crate) fn phone_resizes(self) -> bool {
        matches!(self.session, Session::PhoneResize)
    }

    pub(crate) fn video_settings(self) -> Option<Settings> {
        match self.session {
            Session::Hd => Some(HD_SETTINGS),
            Session::Smooth => Some(SMOOTH_SETTINGS),
            Session::Legacy | Session::Phone | Session::PhoneResize => None,
        }
    }

    pub(crate) fn capture_profile(self) -> Profile {
        self.video_settings()
            .map_or(crate::preview::DEFAULT_PROFILE, |settings| Profile {
                width: settings.width,
                height: settings.height,
                interval: Duration::from_nanos(1_000_000_000 / u64::from(settings.fps)),
            })
    }
    pub(crate) fn from_environment(port: &str, slot: &str) -> Result<Self> {
        let port = port
            .parse::<u16>()
            .ok()
            .filter(|&port| port > 0)
            .ok_or_else(|| Error::new(E_INVALIDARG, "Invalid USB port"))?;
        let code = std::env::var("ZENDEN_ANDROID_CODE")
            .map_err(|_| Error::new(E_INVALIDARG, "Missing Android pairing code"))?;
        Self::new(port, slot.trim(), &code)
    }

    pub(crate) fn new(port: u16, slot: &str, code: &str) -> Result<Self> {
        let invalid = || {
            Error::new(
                E_INVALIDARG,
                "Escribe los 32 caracteres del código de Android.",
            )
        };
        let code = code.trim().as_bytes();
        if code.len() != 32 || !code.iter().all(u8::is_ascii_hexdigit) {
            return Err(invalid());
        }
        let mut key = [0; 16];
        for (byte, pair) in key.iter_mut().zip(code.chunks_exact(2)) {
            let pair = std::str::from_utf8(pair).map_err(|_| invalid())?;
            *byte = u8::from_str_radix(pair, 16).map_err(|_| invalid())?;
        }
        let slot = match slot {
            "1" => 1,
            "2" => 2,
            _ => {
                return Err(Error::new(
                    E_INVALIDARG,
                    "The Android display slot must be 1 or 2",
                ));
            }
        };
        Ok(Self {
            port,
            key,
            slot,
            session: Session::Legacy,
            capabilities: 0,
        })
    }

    pub(crate) fn connect(self) -> Result<TcpStream> {
        let endpoint = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
        let timeout = Duration::from_secs(2);
        let mut stream = TcpStream::connect_timeout(&endpoint, timeout)?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;

        let mut hello = [0; 36];
        let (version, receiver_role, sender_role): (&[u8; 4], &[u8], &[u8]) = match self.session {
            Session::Legacy => (b"ZDA1", b"receiver", b"sender"),
            Session::Hd => (b"ZDA2", b"receiver-hd", b"sender-hd"),
            Session::Smooth => (b"ZDA3", b"receiver-smooth", b"sender-smooth"),
            Session::Phone => (b"ZDA4", b"receiver-phone", b"sender-phone"),
            Session::PhoneResize => (b"ZDA5", b"receiver-phone-resize", b"sender-phone-resize"),
        };
        hello[..4].copy_from_slice(version);
        // Only the filled nonce buffer is passed to the system RNG.
        unsafe { BCryptGenRandom(None, &mut hello[4..], BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok()? };
        stream.write_all(&hello)?;
        let mut response = [0; 64];
        stream.read_exact(&mut response)?;
        let mut nonces = [0; 64];
        nonces[..32].copy_from_slice(&hello[4..]);
        nonces[32..].copy_from_slice(&response[..32]);
        let proof = self.proof(receiver_role, &nonces)?;
        if response[32..]
            .iter()
            .zip(proof)
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            != 0
        {
            return Err(Error::new(
                E_ACCESSDENIED,
                "The Android pairing code did not match",
            ));
        }
        stream.write_all(&self.proof(sender_role, &nonces)?)?;
        let mut ready = [0; 1];
        stream.read_exact(&mut ready)?;
        if ready != [1] {
            return Err(std::io::Error::new(
                ErrorKind::InvalidData,
                "Android rejected the USB session",
            )
            .into());
        }
        Ok(stream)
    }

    fn proof(self, role: &[u8], nonces: &[u8; 64]) -> Result<[u8; 32]> {
        let input = [role, nonces].concat();
        let mut proof = [0; 32];
        // The CNG pseudo-handle selects HMAC-SHA256 and needs no explicit close.
        unsafe {
            BCryptHash(
                BCRYPT_HMAC_SHA256_ALG_HANDLE,
                Some(&self.key),
                &input,
                &mut proof,
            )
            .ok()?
        };
        Ok(proof)
    }
}
