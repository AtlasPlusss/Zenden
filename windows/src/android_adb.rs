use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

// CREATE_NO_WINDOW suppresses a console for adb.exe.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CHECK_RECEIVER: &str =
    "run-as com.zenden.receiver sh -c 'test -p cache/zenden-usb-pairing && echo ready'";

pub(crate) struct Phone {
    adb: PathBuf,
    serial: String,
    model: String,
    authorized: bool,
}

pub(crate) struct Forward {
    adb: PathBuf,
    serial: String,
    pub(crate) port: u16,
}

impl Forward {
    pub(crate) fn open(phone: Phone) -> io::Result<Self> {
        let Phone { adb, serial, .. } = phone;
        let output = execute(
            &adb,
            &["-s", &serial, "forward", "--no-rebind", "tcp:0", "tcp:7801"],
        )?;
        let port = output
            .lines()
            .last()
            .and_then(|line| line.trim().parse::<u16>().ok())
            .filter(|&port| port > 0)
            .ok_or_else(|| io::Error::other("ADB no devolvió un puerto válido."))?;
        Ok(Self { adb, serial, port })
    }

    pub(crate) fn pairing(&self) -> io::Result<([u8; 16], bool, u8)> {
        let bytes = execute_bytes(
            &self.adb,
            &[
                "-s",
                &self.serial,
                "exec-out",
                "run-as",
                "com.zenden.receiver",
                "head",
                "-c",
                "18",
                "cache/zenden-usb-pairing",
            ],
        )?;
        let (key, hd, capabilities) = match bytes.as_slice() {
            [key @ .., 2, capabilities] if key.len() == 16 => (key, true, *capabilities),
            [key @ .., 2] if key.len() == 16 => (key, true, 0),
            key => (key, false, 0),
        };
        key.try_into()
            .map(|key| (key, hd, capabilities))
            .map_err(|_| io::Error::other("Abre Zenden en Android y vuelve a intentar."))
    }
}

impl Phone {
    fn parse(adb: &Path, devices: &str) -> Vec<Self> {
        devices
            .lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                let serial = fields.next()?;
                let state = fields.next()?;
                if !matches!(state, "device" | "offline" | "unauthorized")
                    || serial.contains(':')
                    || serial.ends_with("._adb-tls-connect._tcp")
                {
                    return None;
                }
                let model = fields
                    .find_map(|f| f.strip_prefix("model:"))
                    .unwrap_or("Android");
                Some(Self {
                    adb: adb.to_owned(),
                    serial: serial.to_owned(),
                    model: model.chars().take(32).collect::<String>().replace('_', " "),
                    authorized: state == "device",
                })
            })
            .collect()
    }

    pub(crate) fn list() -> io::Result<Vec<Self>> {
        let adb =
            adb_path().ok_or_else(|| io::Error::other("Falta Android Platform-Tools (ADB)."))?;
        Ok(Self::parse(&adb, &execute(&adb, &["devices", "-l"])?))
    }
    pub(crate) fn serial(&self) -> &str {
        &self.serial
    }
    pub(crate) fn authorized(&self) -> bool {
        self.authorized
    }

    pub(crate) fn find(requested: &str) -> io::Result<Self> {
        let mut matches = Self::list()?
            .into_iter()
            .filter(|phone| phone.serial == requested);
        let phone = matches
            .next()
            .ok_or_else(|| io::Error::other("Dispositivo desconectado."))?;
        if matches.next().is_some() || !phone.authorized {
            return Err(io::Error::other(
                "Revisa la autorización USB del dispositivo.",
            ));
        }
        Ok(phone)
    }

    pub(crate) fn model(&self) -> &str {
        &self.model
    }

    pub(crate) fn receiver_ready(&self) -> bool {
        self.authorized
            && execute(
                &self.adb,
                &["-s", &self.serial, "shell", "-T", CHECK_RECEIVER],
            )
            .is_ok_and(|output| output.trim() == "ready")
    }
}

impl Drop for Forward {
    fn drop(&mut self) {
        let _ = command(&self.adb)
            .args([
                "-s",
                &self.serial,
                "forward",
                "--remove",
                &format!("tcp:{}", self.port),
            ])
            .stdout(Stdio::null())
            .spawn();
    }
}

fn adb_path() -> Option<PathBuf> {
    let locations = [
        std::env::var_os("ANDROID_HOME"),
        std::env::var_os("ANDROID_SDK_ROOT"),
        std::env::var_os("LOCALAPPDATA").map(|path| {
            PathBuf::from(path)
                .join("Android")
                .join("Sdk")
                .into_os_string()
        }),
    ];
    locations
        .into_iter()
        .flatten()
        .map(|sdk| PathBuf::from(sdk).join("platform-tools").join("adb.exe"))
        .chain(
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                .filter(|path| path.is_absolute())
                .map(|path| path.join("adb.exe")),
        )
        .find(|path| path.is_absolute() && path.is_file())
}

fn command(adb: &Path) -> Command {
    let mut command = Command::new(adb);
    command
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    command
}

fn execute(adb: &Path, arguments: &[&str]) -> io::Result<String> {
    execute_bytes(adb, arguments).map(|output| String::from_utf8_lossy(&output).into_owned())
}

fn execute_bytes(adb: &Path, arguments: &[&str]) -> io::Result<Vec<u8>> {
    let mut child = command(adb)
        .args(arguments)
        .stdout(Stdio::piped())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(8);
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other(
                "ADB tardó demasiado. Vuelve a conectar el teléfono.",
            ));
        }
        thread::sleep(Duration::from_millis(30));
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(io::Error::other("ADB no pudo abrir la conexión USB."));
    }
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn list_same_models_by_serial_and_exclude_network_endpoints() {
        let rows = Phone::parse(
            Path::new("adb"),
            "List of devices attached\na device model:Tab_S\nb device model:Tab_S\nc unauthorized\nd offline\n192.0.2.1:5555 device\nfoo._adb-tls-connect._tcp device",
        );
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].model(), "Tab S");
        assert_ne!(rows[0].serial(), rows[1].serial());
        assert!(!rows[2].authorized());
        assert!(!rows[3].authorized());
    }
}
