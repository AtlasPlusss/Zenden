use crate::{codec::Settings, preview::Profile};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;
use windows::Win32::Foundation::{E_ACCESSDENIED, E_INVALIDARG};
use windows::Win32::Security::Cryptography::{
    BCRYPT_HMAC_SHA256_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom, BCryptHash,
};
use windows::core::{Error, Result};

pub(crate) const WIFI_PAIRING_LOST: windows::core::HRESULT =
    windows::core::HRESULT(0x8004_2601u32 as i32);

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

pub(crate) const LIGHT_WIDTH: usize = 960;
pub(crate) const LIGHT_HEIGHT: usize = 540;
const LIGHT_SETTINGS: Settings = Settings {
    width: LIGHT_WIDTH,
    height: LIGHT_HEIGHT,
    bitrate: 6_000_000,
    ..FAST_SETTINGS
};

const FAST_SETTINGS: Settings = Settings {
    fps: 60,
    bitrate: 10_000_000,
    ..HD_SETTINGS
};

#[derive(Clone, Copy)]
pub(crate) enum VideoRate {
    Stable,
    Smooth,
    Fast,
    FastLight,
}

impl VideoRate {
    pub(crate) fn next(self) -> Self {
        match self {
            Self::Stable => Self::Smooth,
            Self::Smooth => Self::Fast,
            Self::Fast => Self::FastLight,
            Self::FastLight => Self::Stable,
        }
    }
}

#[derive(Clone, Copy)]
enum Session {
    Legacy,
    Hd,
    Smooth,
    Fast,
    FastLight,
    Phone,
    PhoneResize,
    PhoneControl,
}
pub(crate) const HD_MAX_FRAME: usize = 512 * 1024;
/// 1080p is offered only to receivers that ask for it, which accept this unit size.
pub(crate) const FULL_MAX_FRAME: usize = 1024 * 1024;
pub(crate) const FULL_WIDTH: usize = 1920;
pub(crate) const FULL_HEIGHT: usize = 1080;

#[derive(Clone, Copy)]
pub(crate) struct Target {
    port: u16,
    wifi: Option<crate::lan::Pairing>,
    key: [u8; 16],
    pub(crate) slot: u32,
    session: Session,
    capabilities: u8,
}

impl Target {
    pub(crate) fn automatic(
        port: u16,
        slot: u32,
        (key, hd, capabilities): ([u8; 16], bool, u8),
    ) -> Self {
        let session = if hd { Session::Hd } else { Session::Legacy };
        Self {
            port,
            wifi: None,
            slot,
            key,
            session,
            capabilities,
        }
    }

    pub(crate) fn wifi(slot: u32, pairing: crate::lan::Pairing) -> Self {
        let mut target = Self::automatic(7802, slot, (pairing.key, true, 7));
        target.wifi = Some(pairing);
        target
    }

    pub(crate) fn is_wifi(self) -> bool {
        self.wifi.is_some()
    }

    pub(crate) fn connect_wifi(self) -> Result<crate::lan::Stream> {
        let pairing = self.wifi.ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
        let mut stream = crate::lan::Stream::connect(pairing, Duration::from_secs(5))
            .map_err(|error| Error::new(WIFI_PAIRING_LOST, error.to_string()))?;
        self.authenticate(&mut stream).map_err(|_| {
            Error::new(
                WIFI_PAIRING_LOST,
                "Android cerró o renovó el vínculo Wi-Fi. Abre Wi-Fi local y vuelve a vincular.",
            )
        })?;
        Ok(stream)
    }
    pub(crate) fn with_rate(mut self, rate: VideoRate) -> Self {
        self.session = match rate {
            // Interactive receivers need both AVC modes at the selected cadence.
            VideoRate::Fast | VideoRate::FastLight
                if self.capabilities & 33 == 33 && self.capabilities & 24 != 24 =>
            {
                Session::Smooth
            }
            VideoRate::Fast if self.capabilities & 8 != 0 => Session::Fast,
            VideoRate::Fast | VideoRate::FastLight if self.capabilities & 16 != 0 => {
                Session::FastLight
            }
            VideoRate::Fast | VideoRate::FastLight | VideoRate::Smooth
                if self.capabilities & 1 != 0 =>
            {
                Session::Smooth
            }
            _ => self.session,
        };
        self
    }

    pub(crate) fn interactive(self) -> bool {
        self.capabilities & 32 != 0
            && match self.session {
                Session::Fast | Session::FastLight => self.capabilities & 24 == 24,
                Session::Smooth | Session::Hd => true,
                _ => false,
            }
    }

    pub(crate) fn gestures(self) -> bool {
        self.interactive() && self.capabilities & 128 != 0
    }
    pub(crate) fn phone(mut self) -> Result<Self> {
        if self.capabilities & 2 == 0 {
            return Err(Error::new(
                E_INVALIDARG,
                "En Android, toca Compartir con PC y acepta el permiso.",
            ));
        }
        self.session = if self.capabilities & 64 != 0 || self.is_wifi() {
            Session::PhoneControl
        } else if self.capabilities & 4 != 0 {
            Session::PhoneResize
        } else {
            Session::Phone
        };
        Ok(self)
    }

    pub(crate) fn phone_resizes(self) -> bool {
        matches!(self.session, Session::PhoneResize | Session::PhoneControl)
    }

    pub(crate) fn phone_controls(self) -> bool {
        matches!(self.session, Session::PhoneControl)
    }

    pub(crate) fn legacy_phone(mut self) -> Self {
        self.session = Session::PhoneResize;
        self
    }

    pub(crate) fn video_settings(self) -> Option<Settings> {
        match self.session {
            Session::Hd => Some(HD_SETTINGS),
            Session::Smooth => Some(SMOOTH_SETTINGS),
            Session::Fast => Some(FAST_SETTINGS),
            Session::FastLight => Some(LIGHT_SETTINGS),
            Session::Legacy | Session::Phone | Session::PhoneResize | Session::PhoneControl => None,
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
        let slot = slot
            .parse::<u32>()
            .ok()
            .filter(|slot| *slot > 0)
            .ok_or_else(|| Error::new(E_INVALIDARG, "Invalid Android display number"))?;
        Ok(Self {
            port,
            wifi: None,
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

        self.authenticate(&mut stream)?;
        Ok(stream)
    }

    fn authenticate(self, stream: &mut (impl Read + Write)) -> Result<()> {
        let mut hello = [0; 36];
        let (version, receiver_role, sender_role): (&[u8; 4], &[u8], &[u8]) = match self.session {
            Session::Legacy => (b"ZDA1", b"receiver", b"sender"),
            Session::Hd => (b"ZDA2", b"receiver-hd", b"sender-hd"),
            Session::Smooth => (b"ZDA3", b"receiver-smooth", b"sender-smooth"),
            Session::Fast => (b"ZDA6", b"receiver-fast", b"sender-fast"),
            Session::FastLight => (b"ZDA7", b"receiver-fast-light", b"sender-fast-light"),
            Session::Phone => (b"ZDA4", b"receiver-phone", b"sender-phone"),
            Session::PhoneResize => (b"ZDA5", b"receiver-phone-resize", b"sender-phone-resize"),
            Session::PhoneControl => (b"ZDA8", b"receiver-phone-control", b"sender-phone-control"),
        };
        hello[..4].copy_from_slice(version);
        // Only the filled nonce buffer is passed to the system RNG.
        unsafe { BCryptGenRandom(None, &mut hello[4..], BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok()? };
        stream.write_all(&hello)?;
        stream.flush()?;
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
        stream.flush()?;
        let mut ready = [0; 1];
        stream.read_exact(&mut ready)?;
        if ready != [1] {
            return Err(std::io::Error::new(
                ErrorKind::InvalidData,
                "Android rejected the USB session",
            )
            .into());
        }
        Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_controls_require_negotiation_and_both_fast_sizes() {
        for (caps, fps, live) in [
            (25, 60, false),
            (57, 60, true),
            (49, 30, true),
            (41, 30, true),
        ] {
            let t = Target::automatic(7801, 1, ([0; 16], true, caps)).with_rate(VideoRate::Fast);
            assert_eq!(t.interactive(), live);
            assert_eq!(t.video_settings().unwrap().fps, fps);
        }
    }
    #[test]
    fn fast_profile_falls_back_to_the_receivers_supported_rate() {
        for (capabilities, expected) in [(9, 60), (1, 30), (0, 15)] {
            let target = Target::automatic(7801, 1, ([0; 16], true, capabilities));
            assert_eq!(
                target
                    .with_rate(VideoRate::Fast)
                    .video_settings()
                    .unwrap()
                    .fps,
                expected
            );
        }
        let light = Target::automatic(7801, 1, ([0; 16], true, 17));
        let chosen = light.with_rate(VideoRate::Fast).video_settings().unwrap();
        assert_eq!((chosen.width, chosen.fps), (LIGHT_WIDTH, 60));
        let legacy = Target::automatic(7801, 1, ([0; 16], false, 0));
        assert!(legacy.with_rate(VideoRate::Fast).video_settings().is_none());
    }
}
