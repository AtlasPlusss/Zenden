use std::ffi::c_void;
use std::fs;
use std::io::{self, Read, Write};
use std::mem::size_of;
use std::os::windows::fs::MetadataExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SP_INF_SIGNER_INFO_V2_W, SetupVerifyInfFileW,
};
use windows::Win32::Devices::Enumeration::Pnp::{
    HSWDEVICE, SW_DEVICE_CREATE_INFO, SWDeviceCapabilitiesDriverRequired,
    SWDeviceCapabilitiesRemovable, SwDeviceClose, SwDeviceCreate,
};
use windows::Win32::Foundation::{
    CERT_E_UNTRUSTEDROOT, E_FAIL, E_INVALIDARG, ERROR_SUCCESS_REBOOT_REQUIRED, HANDLE, HWND,
    WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Security::Cryptography::{
    BCRYPT_SHA256_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom, BCryptHash,
};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{
    CreateEventW, CreateSemaphoreW, EVENT_MODIFY_STATE, GetExitCodeProcess, OpenEventW,
    OpenProcess, OpenSemaphoreW, PROCESS_SYNCHRONIZE, ReleaseSemaphore, ResetEvent,
    SYNCHRONIZATION_SYNCHRONIZE, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{Error, HRESULT, HSTRING, PCWSTR, Result, w};

mod package {
    include!(concat!(env!("OUT_DIR"), "/test_driver.rs"));
}

struct DriverFiles(PathBuf);

impl DriverFiles {
    fn extract() -> Result<Option<Self>> {
        if package::DRIVER.is_empty() {
            return Ok(None);
        }
        let mut nonce = [0u8; 16];
        // A fresh directory isolates each check from parallel processes and stale files.
        unsafe { BCryptGenRandom(None, &mut nonce, BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok()? };
        let suffix: String = nonce.iter().map(|byte| format!("{byte:02x}")).collect();
        let path = std::env::temp_dir().join(format!("zenden-driver-{suffix}"));
        fs::create_dir(&path)?;
        let files = Self(path);
        for (name, contents) in package::DRIVER {
            fs::write(files.0.join(name), contents)?;
        }
        Ok(Some(files))
    }

    fn inf(&self) -> PathBuf {
        self.0.join("IddSampleDriver.inf")
    }

    fn verify(&self) -> Result<()> {
        let inf_path = self.inf();
        let inf = HSTRING::from(inf_path.as_os_str());
        let mut signer = SP_INF_SIGNER_INFO_V2_W {
            cbSize: size_of::<SP_INF_SIGNER_INFO_V2_W>() as u32,
            ..Default::default()
        };
        // SetupAPI reads the INF/catalog. It does not stage a driver or change trust settings.
        if !unsafe { SetupVerifyInfFileW(&inf, None, &mut signer) }.as_bool() {
            let code = Error::from_thread().code();
            return Err(driver_error(code));
        }
        Ok(())
    }
}

impl Drop for DriverFiles {
    fn drop(&mut self) {
        for (name, _) in package::DRIVER {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

fn driver_error(code: HRESULT) -> Error {
    if code == CERT_E_UNTRUSTEDROOT {
        return Error::new(
            code,
            "Windows no confía en la firma del controlador (0x800B0109).",
        );
    }
    if code == HRESULT::from_win32(ERROR_SUCCESS_REBOOT_REQUIRED.0) {
        return Error::new(
            code,
            "Windows instaló el controlador y necesita reiniciarse antes de extender.",
        );
    }
    Error::new(
        code,
        format!(
            "No se pudo preparar la pantalla virtual. Código de Windows: {:#010X}.",
            code.0 as u32
        ),
    )
}

// Installed x64 MttVDD 26.12.3.103. A new release needs a separate review.
const VDD_SHA256: [u8; 32] = [
    0xb0, 0xe3, 0x9e, 0x6e, 0xa0, 0x11, 0x71, 0xf1, 0xdc, 0xa7, 0xb0, 0x47, 0xd0, 0x91, 0x00, 0x40,
    0x0f, 0x40, 0x88, 0x3c, 0xe6, 0xa4, 0xfe, 0x1b, 0x37, 0xeb, 0x80, 0xac, 0x09, 0x5d, 0x78, 0x28,
];

fn verify_vdd() -> Result<()> {
    let mut path = [0; 512];
    // Windows writes at most the supplied slice length.
    let len = unsafe { GetSystemDirectoryW(Some(&mut path)) } as usize;
    if len == 0 || len >= path.len() {
        return Err(Error::new(
            E_FAIL,
            "No se encontró el directorio de Windows.",
        ));
    }
    let dll =
        PathBuf::from(String::from_utf16_lossy(&path[..len])).join(r"drivers\UMDF\MttVDD.dll");
    let bytes = fs::read(dll).map_err(|_| {
        Error::new(
            E_FAIL,
            "Instala Virtual Display Driver x64 26.12.3 en Windows para extender.",
        )
    })?;
    let mut hash = [0; 32];
    // CNG hashes the in-memory file using a borrowed SHA-256 pseudo-handle.
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, &bytes, &mut hash).ok()? };
    if hash != VDD_SHA256 {
        return Err(Error::new(
            E_FAIL,
            "El controlador no coincide con Virtual Display Driver x64 26.12.3.",
        ));
    }
    Ok(())
}

pub(crate) fn verify_driver() -> Result<()> {
    if let Some(files) = DriverFiles::extract()? {
        return files.verify();
    }
    verify_vdd()
}

fn stage_embedded_package() -> Result<()> {
    let Some(files) = DriverFiles::extract()? else {
        return Ok(());
    };
    files.verify()?;
    let mut system_path = [0; 512];
    // Windows writes at most the size of the supplied buffer.
    let length = unsafe { GetSystemDirectoryW(Some(&mut system_path)) } as usize;
    if length == 0 || length >= system_path.len() {
        return Err(Error::from_thread());
    }
    let staging_tool =
        PathBuf::from(String::from_utf16_lossy(&system_path[..length])).join("pnputil.exe");
    let status = Command::new(staging_tool)
        .arg("/add-driver")
        .arg(files.inf())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !status.success() {
        let code = status
            .code()
            .map_or(E_FAIL, |code| HRESULT::from_win32(code as u32));
        return Err(driver_error(code));
    }
    Ok(())
}

/// The elevated helper owns the device. This handle owns cancellation and observes readiness.
pub(crate) struct DisplayProcess(std::rc::Rc<DisplayBroker>);
pub(crate) struct DisplayBroker {
    request: OwnedHandle,
    idle: OwnedHandle,
    stop: OwnedHandle,
    ready: OwnedHandle,
    process: OwnedHandle,
}

impl DisplayBroker {
    pub(crate) fn launch(owner: HWND) -> Result<Self> {
        let mut nonce = [0u8; 16];
        // Use a fresh name for each launch so an earlier helper cannot signal this session.
        unsafe { BCryptGenRandom(None, &mut nonce, BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok()? };
        let nonce: String = nonce.iter().map(|byte| format!("{byte:02x}")).collect();
        let (stop_name, ready_name) = event_names(&nonce);
        let path = HSTRING::from(std::env::current_exe()?.as_os_str());
        let parameters = HSTRING::from(format!("--display-helper {} {nonce}", std::process::id()));
        // All string buffers stay live through ShellExecuteExW. No child window is opened.
        unsafe {
            let (request_name, idle_name) = broker_names(&nonce);
            let request =
                OwnedHandle::from_raw_handle(CreateSemaphoreW(None, 0, 255, &request_name)?.0);
            let idle = OwnedHandle::from_raw_handle(CreateEventW(None, true, true, &idle_name)?.0);
            let stop =
                OwnedHandle::from_raw_handle(CreateEventW(None, false, false, &stop_name)?.0);
            let ready =
                OwnedHandle::from_raw_handle(CreateEventW(None, true, false, &ready_name)?.0);
            let mut launch = SHELLEXECUTEINFOW {
                cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
                hwnd: owner,
                lpVerb: w!("runas"),
                lpFile: PCWSTR(path.as_ptr()),
                lpParameters: PCWSTR(parameters.as_ptr()),
                nShow: SW_HIDE.0,
                ..Default::default()
            };
            ShellExecuteExW(&mut launch)?;
            if launch.hProcess.is_invalid() {
                return Err(Error::new(
                    E_FAIL,
                    "Windows did not start the display helper.",
                ));
            }
            let process = OwnedHandle::from_raw_handle(launch.hProcess.0);
            Ok(Self {
                request,
                idle,
                stop,
                ready,
                process,
            })
        }
    }

    pub(crate) fn start(self: &std::rc::Rc<Self>, count: u8) -> Result<DisplayProcess> {
        self.start_with(count, || {
            if package::DRIVER.is_empty() {
                MonitorOptions::refresh(Path::new(MonitorOptions::DIR), count)?;
            }
            Ok(())
        })
    }

    fn start_with(
        self: &std::rc::Rc<Self>,
        count: u8,
        prepare: impl FnOnce() -> Result<()>,
    ) -> Result<DisplayProcess> {
        if count == 0 {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        // Only one shared adapter may be active. The helper signals idle after dropping it.
        unsafe {
            if WaitForSingleObject(HANDLE(self.process.as_raw_handle()), 0) != WAIT_TIMEOUT {
                return Err(Error::new(
                    E_FAIL,
                    "El asistente terminó. Vuelve a abrir Zenden.",
                ));
            }
            if WaitForSingleObject(HANDLE(self.idle.as_raw_handle()), 2500) != WAIT_OBJECT_0 {
                return Err(Error::new(
                    E_FAIL,
                    "La pantalla anterior se está cerrando. Vuelve a intentarlo.",
                ));
            }
            prepare()?;
            ResetEvent(HANDLE(self.idle.as_raw_handle()))?;
            ResetEvent(HANDLE(self.ready.as_raw_handle()))?;
            ReleaseSemaphore(HANDLE(self.request.as_raw_handle()), i32::from(count), None)?;
        }
        Ok(DisplayProcess(self.clone()))
    }
}
impl DisplayProcess {
    pub(crate) fn ready(&self) -> Result<bool> {
        // These are owned event and process handles. Poll without blocking the UI.
        unsafe {
            let process = HANDLE(self.0.process.as_raw_handle());
            match WaitForSingleObject(process, 0) {
                WAIT_TIMEOUT => {}
                WAIT_OBJECT_0 => {
                    let mut code = 0;
                    GetExitCodeProcess(process, &mut code)?;
                    let code = if code == 0 {
                        E_FAIL
                    } else {
                        HRESULT(code as i32)
                    };
                    return Err(driver_error(code));
                }
                _ => return Err(Error::from_thread()),
            }
            match WaitForSingleObject(HANDLE(self.0.ready.as_raw_handle()), 0) {
                WAIT_OBJECT_0 => Ok(true),
                WAIT_TIMEOUT => Ok(false),
                _ => Err(Error::from_thread()),
            }
        }
    }
}

impl Drop for DisplayProcess {
    fn drop(&mut self) {
        let _ = unsafe { SetEvent(HANDLE(self.0.stop.as_raw_handle())) };
    }
}

fn event_names(nonce: &str) -> (HSTRING, HSTRING) {
    (
        HSTRING::from(format!(r"Local\Zenden-display-{nonce}-stop")),
        HSTRING::from(format!(r"Local\Zenden-display-{nonce}-ready")),
    )
}

// MttVDD reads its monitor count once during adapter startup. Only the desktop
// process can refresh an existing Zenden-format file before requesting an adapter.
struct MonitorOptions(String);
impl MonitorOptions {
    const DIR: &'static str = r"C:\VirtualDisplayDriver";
    const FILE: &'static str = r"C:\VirtualDisplayDriver\option.txt";
    /// Modes the redesign streams: 480p30, 720p and 1080p at 30, 60 and 120 Hz.
    /// The first line after the count stays 720p60, the mode Zenden selects.
    const MODES: &'static str = "1280,720,60\n1920,1080,60\n1280,720,30\n1920,1080,30\n\
        1280,720,120\n1920,1080,120\n854,480,30\n";
    fn contents(count: u8) -> String {
        format!("{count}\n{}", Self::MODES)
    }

    /// The 60 Hz-only file earlier Zenden builds wrote; refresh upgrades it.
    fn legacy(count: u8) -> String {
        format!("{count}\n1280,720,60\n1920,1080,60\n")
    }

    fn existing_count(directory: &Path) -> io::Result<Option<u8>> {
        const REPARSE_POINT: u32 = 0x400;
        let read_count = || -> io::Result<Option<u8>> {
            let dir = fs::symlink_metadata(directory)?;
            let file = directory.join("option.txt");
            let metadata = fs::symlink_metadata(&file)?;
            if !dir.is_dir()
                || !metadata.is_file()
                || (dir.file_attributes() | metadata.file_attributes()) & REPARSE_POINT != 0
                || metadata.len() > 256
            {
                return Ok(None);
            }
            let mut bytes = Vec::new();
            fs::File::open(file)?.take(256).read_to_end(&mut bytes)?;
            Ok(std::str::from_utf8(&bytes)
                .ok()
                .and_then(|text| text.lines().next())
                .and_then(|line| line.parse::<u8>().ok())
                .filter(|&count| {
                    count > 0
                        && (Self::contents(count).as_bytes() == bytes
                            || Self::legacy(count).as_bytes() == bytes)
                }))
        };
        match read_count() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            result => result,
        }
    }

    fn refresh(directory: &Path, count: u8) -> Result<()> {
        let current = fs::read(directory.join("option.txt"))
            .is_ok_and(|bytes| bytes == Self::contents(count).as_bytes());
        if current || Self::existing_count(directory)?.is_none() {
            return Ok(());
        }
        let mut nonce = [0_u8; 16];
        // The system RNG fills this bounded name buffer.
        unsafe { BCryptGenRandom(None, &mut nonce, BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok()? };
        let suffix: String = nonce.iter().map(|byte| format!("{byte:02x}")).collect();
        let temp = directory.join(format!(".zenden-{suffix}.tmp"));
        let mut file = fs::File::create_new(&temp)?;
        let result = file.write_all(Self::contents(count).as_bytes());
        drop(file);
        let result = result.and_then(|()| fs::rename(&temp, directory.join("option.txt")));
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result.map_err(Error::from)
    }

    fn create(count: u8) -> Result<Option<Self>> {
        if count == 1 || !package::DRIVER.is_empty() {
            return Ok(None);
        }
        if Self::existing_count(Path::new(Self::DIR))? == Some(count) {
            return Ok(None);
        }
        fs::create_dir(Self::DIR)?;
        let mut file = fs::File::create_new(Self::FILE)?;
        let options = Self(Self::contents(count));
        file.write_all(options.0.as_bytes())?;
        Ok(Some(options))
    }
}
impl Drop for MonitorOptions {
    fn drop(&mut self) {
        if fs::read_to_string(Self::FILE).is_ok_and(|text| text == self.0) {
            let _ = fs::remove_file(Self::FILE);
            let _ = fs::remove_dir(Self::DIR);
        }
    }
}

fn broker_names(nonce: &str) -> (HSTRING, HSTRING) {
    (
        HSTRING::from(format!(r"Local\Zenden-display-{nonce}-count")),
        HSTRING::from(format!(r"Local\Zenden-display-{nonce}-idle")),
    )
}
pub(crate) fn run_helper(pid: &str, nonce: &str) -> Result<()> {
    run_requests(pid, nonce, serve_adapter)
}
fn run_requests(
    pid: &str,
    nonce: &str,
    mut serve: impl FnMut([HANDLE; 2], HANDLE, u8) -> Result<()>,
) -> Result<()> {
    let pid = pid
        .parse::<u32>()
        .ok()
        .filter(|&id| id != 0)
        .ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
    if nonce.len() != 32 || !nonce.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return Err(Error::from_hresult(E_INVALIDARG));
    }
    let (stop, ready) = event_names(nonce);
    // Open only the parent process for synchronization and the two session events.
    let (parent, stop, ready) = unsafe {
        (
            OwnedHandle::from_raw_handle(OpenProcess(PROCESS_SYNCHRONIZE, false, pid)?.0),
            OwnedHandle::from_raw_handle(OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, &stop)?.0),
            OwnedHandle::from_raw_handle(OpenEventW(EVENT_MODIFY_STATE, false, &ready)?.0),
        )
    };
    let (request_name, idle_name) = broker_names(nonce);
    // Random session names identify synchronization objects created by the UI.
    let (request, idle) = unsafe {
        (
            OwnedHandle::from_raw_handle(
                OpenSemaphoreW(SYNCHRONIZATION_SYNCHRONIZE, false, &request_name)?.0,
            ),
            OwnedHandle::from_raw_handle(OpenEventW(EVENT_MODIFY_STATE, false, &idle_name)?.0),
        )
    };
    let parent = HANDLE(parent.as_raw_handle());
    let request = HANDLE(request.as_raw_handle());
    loop {
        // The sole request value is a bounded monitor count, never a command or path.
        match unsafe { WaitForMultipleObjects(&[parent, request], false, u32::MAX) } {
            WAIT_OBJECT_0 => return Ok(()),
            value if value.0 == WAIT_OBJECT_0.0 + 1 => {}
            _ => return Err(Error::from_thread()),
        }
        let mut count = 1u8;
        while count < u8::MAX && unsafe { WaitForSingleObject(request, 0) } == WAIT_OBJECT_0 {
            count += 1;
        }
        serve(
            [parent, HANDLE(stop.as_raw_handle())],
            HANDLE(ready.as_raw_handle()),
            count,
        )?;
        unsafe { SetEvent(HANDLE(idle.as_raw_handle()))? };
    }
}
fn serve_adapter(exits: [HANDLE; 2], ready: HANDLE, count: u8) -> Result<()> {
    // Cancel if the original desktop exited or stopped, even during driver preparation.
    if unsafe { WaitForMultipleObjects(&exits, false, 0) } != WAIT_TIMEOUT {
        return Ok(());
    }
    stage_embedded_package()?;
    if unsafe { WaitForMultipleObjects(&exits, false, 0) } != WAIT_TIMEOUT {
        return Ok(());
    }
    let _options = MonitorOptions::create(count)?;
    let device = VirtualDisplay::create(1)?;
    let deadline = Instant::now() + Duration::from_secs(15);
    while !device.ready()? {
        match unsafe { WaitForMultipleObjects(&exits, false, 50) } {
            WAIT_TIMEOUT if Instant::now() >= deadline => {
                return Err(Error::new(E_FAIL, "Virtual display enumeration timed out."));
            }
            WAIT_TIMEOUT => {}
            WAIT_FAILED => return Err(Error::from_thread()),
            _ => return Ok(()),
        }
    }
    unsafe { SetEvent(ready)? };
    // Handle-owned PnP lifetime ends on Stop, host exit or helper failure.
    if unsafe { WaitForMultipleObjects(&exits, false, u32::MAX) } == WAIT_FAILED {
        return Err(Error::from_thread());
    }
    Ok(())
}

pub(crate) struct VirtualDisplay {
    handle: HSWDEVICE,
    result: Box<OnceLock<HRESULT>>,
}

impl VirtualDisplay {
    pub(crate) fn create(slot: u32) -> Result<Self> {
        let result = Box::new(OnceLock::new());
        let instance = HSTRING::from(format!("AndroidDisplay{slot}"));
        let description = HSTRING::from(format!("Zenden Android Display {slot}"));
        let create = SW_DEVICE_CREATE_INFO {
            cbSize: size_of::<SW_DEVICE_CREATE_INFO>() as u32,
            pszInstanceId: PCWSTR(instance.as_ptr()),
            pszzHardwareIds: if package::DRIVER.is_empty() {
                verify_vdd()?;
                w!("MttVDD\0Root\\MttVDD\0")
            } else {
                w!("Root\\IddSampleDriver\0")
            },
            pszDeviceDescription: PCWSTR(description.as_ptr()),
            CapabilityFlags: (SWDeviceCapabilitiesDriverRequired.0
                | SWDeviceCapabilitiesRemovable.0) as u32,
            ..Default::default()
        };
        // The boxed callback context remains valid until SwDeviceClose returns.
        let context = (&*result as *const OnceLock<HRESULT>).cast::<c_void>();
        let handle = unsafe {
            SwDeviceCreate(
                w!("Zenden"),
                w!("HTREE\\ROOT\\0"),
                &create,
                None,
                Some(on_created),
                Some(context),
            )?
        };
        Ok(Self { handle, result })
    }

    pub(crate) fn ready(&self) -> Result<bool> {
        match self.result.get() {
            Some(result) => result.ok().map(|()| true),
            None => Ok(false),
        }
    }
}

impl Drop for VirtualDisplay {
    fn drop(&mut self) {
        // The handle lifetime controls device presence, and closing waits for callbacks.
        unsafe { SwDeviceClose(self.handle) };
    }
}

unsafe extern "system" fn on_created(
    _: HSWDEVICE,
    status: HRESULT,
    context: *const c_void,
    _: PCWSTR,
) {
    // SwDeviceCreate received the stable box pointer owned by VirtualDisplay.
    let result = unsafe { &*context.cast::<OnceLock<HRESULT>>() };
    let _ = result.set(status);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refreshes_a_stale_zenden_monitor_count_and_preserves_custom_options() -> Result<()> {
        let directory =
            std::env::temp_dir().join(format!("zenden-monitor-options-{}", std::process::id()));
        fs::create_dir(&directory)?;
        let path = directory.join("option.txt");
        fs::write(&path, MonitorOptions::legacy(1))?;
        MonitorOptions::refresh(&directory, 1)?;
        assert_eq!(fs::read_to_string(&path)?, MonitorOptions::contents(1));
        fs::write(&path, MonitorOptions::contents(2))?;
        MonitorOptions::refresh(&directory, 1)?;
        assert_eq!(MonitorOptions::existing_count(&directory)?, Some(1));
        MonitorOptions::refresh(&directory, 3)?;
        assert_eq!(MonitorOptions::existing_count(&directory)?, Some(3));
        let custom = "2\n2560,1440,60\n";
        fs::write(&path, custom)?;
        MonitorOptions::refresh(&directory, 1)?;
        assert_eq!(fs::read_to_string(&path)?, custom);
        fs::remove_file(path)?;
        fs::remove_dir(directory)?;
        Ok(())
    }

    #[test]
    fn reuse_helper_for_one_then_three_screens() -> Result<()> {
        let nonce = format!("{:032x}", std::process::id());
        let (stop_name, ready_name) = event_names(&nonce);
        let (request_name, idle_name) = broker_names(&nonce);
        // These handles use the real local IPC names but a simulated adapter.
        let broker = unsafe {
            std::rc::Rc::new(DisplayBroker {
                stop: OwnedHandle::from_raw_handle(CreateEventW(None, false, false, &stop_name)?.0),
                ready: OwnedHandle::from_raw_handle(
                    CreateEventW(None, true, false, &ready_name)?.0,
                ),
                request: OwnedHandle::from_raw_handle(
                    CreateSemaphoreW(None, 0, 255, &request_name)?.0,
                ),
                idle: OwnedHandle::from_raw_handle(CreateEventW(None, true, true, &idle_name)?.0),
                process: OwnedHandle::from_raw_handle(
                    OpenProcess(PROCESS_SYNCHRONIZE, false, std::process::id())?.0,
                ),
            })
        };
        let thread = std::thread::spawn(move || {
            let mut seen = Vec::new();
            let _ = run_requests(
                &std::process::id().to_string(),
                &nonce,
                |exits, ready, count| {
                    seen.push(count);
                    unsafe {
                        SetEvent(ready)?;
                        assert_eq!(
                            WaitForMultipleObjects(&exits, false, 3000).0,
                            WAIT_OBJECT_0.0 + 1
                        );
                    }
                    if seen.len() == 2 {
                        return Err(Error::from_hresult(E_FAIL));
                    }
                    Ok(())
                },
            );
            seen
        });
        assert!(broker.start(0).is_err());
        for count in [1, 3] {
            let session = broker.start_with(count, || Ok(()))?;
            let deadline = Instant::now() + Duration::from_secs(3);
            while !session.ready()? {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        assert_eq!(thread.join().unwrap(), [1, 3]);
        Ok(())
    }
}
