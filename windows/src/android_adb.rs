use std::ffi::OsString;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

// CREATE_NO_WINDOW suppresses a console for adb.exe.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(crate) struct Forward {
    adb: PathBuf,
    serial: String,
    pub(crate) port: u16,
}

impl Forward {
    pub(crate) fn open(requested: &str) -> io::Result<Self> {
        let adb =
            adb_path().ok_or_else(|| io::Error::other("Falta Android Platform-Tools (ADB)."))?;
        let devices = execute(&adb, &["devices"])?;
        let mut rows = devices
            .lines()
            .filter_map(|line| {
                let mut columns = line.split_whitespace();
                let serial = columns.next()?;
                let state = columns.next()?;
                (state == "device" || state == "unauthorized" || state == "offline")
                    .then_some((serial, state))
            })
            .filter(|(serial, _)| requested.is_empty() || *serial == requested);
        let Some((serial, status)) = rows.next() else {
            return Err(io::Error::other(
                "No se detectó el teléfono. Revisa el cable y la depuración USB.",
            ));
        };
        if rows.next().is_some() {
            return Err(io::Error::other(
                "Hay varios dispositivos. Escribe el número de serie del teléfono.",
            ));
        }
        if status != "device" {
            return Err(io::Error::other(
                "Desbloquea el teléfono y acepta el aviso de depuración USB.",
            ));
        }
        let output = execute(
            &adb,
            &["-s", serial, "forward", "--no-rebind", "tcp:0", "tcp:7801"],
        )?;
        let port = output
            .lines()
            .last()
            .and_then(|line| line.trim().parse::<u16>().ok())
            .filter(|&port| port > 0)
            .ok_or_else(|| io::Error::other("ADB no devolvió un puerto válido."))?;
        Ok(Self {
            adb,
            serial: serial.to_owned(),
            port,
        })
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
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_else(OsString::new))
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
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
