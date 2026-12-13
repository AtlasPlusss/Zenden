use std::ffi::c_void;
use std::fs;
use std::io;
use std::mem::size_of;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows::Win32::Devices::Enumeration::Pnp::{
    HSWDEVICE, SW_DEVICE_CREATE_INFO, SWDeviceCapabilitiesDriverRequired,
    SWDeviceCapabilitiesRemovable, SwDeviceClose, SwDeviceCreate,
};
use windows::Win32::Foundation::{
    E_FAIL, E_INVALIDARG, HANDLE, HWND, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, GetExitCodeProcess, OpenEventW, OpenProcess,
    PROCESS_SYNCHRONIZE, SYNCHRONIZATION_SYNCHRONIZE, SetEvent, WaitForMultipleObjects,
    WaitForSingleObject,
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

// Distinguish a rejected test package from failures creating the software device.
const DRIVER_PACKAGE_REJECTED: HRESULT = HRESULT(0x8004_2018u32 as i32);

fn stage_embedded_package() -> Result<()> {
    if package::DRIVER.is_empty() {
        return Ok(());
    }
    let mut system_path = [0; 512];
    // Windows writes at most the size of the supplied buffer.
    let length = unsafe { GetSystemDirectoryW(Some(&mut system_path)) } as usize;
    if length == 0 || length >= system_path.len() {
        return Err(windows::core::Error::from_thread());
    }
    let staging_tool =
        PathBuf::from(String::from_utf16_lossy(&system_path[..length])).join("pnputil.exe");
    let mut nonce = [0; 8];
    // The RNG writes only into the nonce buffer.
    unsafe { BCryptGenRandom(None, &mut nonce, BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok()? };
    let directory =
        std::env::temp_dir().join(format!("zenden-driver-{:016x}", u64::from_ne_bytes(nonce)));
    fs::create_dir(&directory)?;
    let install = (|| -> io::Result<bool> {
        for (name, contents) in package::DRIVER {
            fs::write(directory.join(name), contents)?;
        }
        let status = Command::new(staging_tool)
            .arg("/add-driver")
            .arg(directory.join("IddSampleDriver.inf"))
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        if !status.success() {
            return Ok(false);
        }
        Ok(true)
    })();
    for (name, _) in package::DRIVER {
        let _ = fs::remove_file(directory.join(name));
    }
    let _ = fs::remove_dir(directory);
    if !install? {
        return Err(Error::from_hresult(DRIVER_PACKAGE_REJECTED));
    }
    Ok(())
}

/// The elevated helper owns the device. This handle owns cancellation and observes readiness.
pub(crate) struct DisplayProcess {
    stop: OwnedHandle,
    ready: OwnedHandle,
    process: OwnedHandle,
}

impl DisplayProcess {
    pub(crate) fn launch(owner: HWND, slot: u8) -> Result<Self> {
        let mut nonce = [0u8; 16];
        // Use a fresh name for each launch so an earlier helper cannot signal this session.
        unsafe { BCryptGenRandom(None, &mut nonce, BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok()? };
        let nonce: String = nonce.iter().map(|byte| format!("{byte:02x}")).collect();
        let (stop_name, ready_name) = event_names(&nonce);
        let path = HSTRING::from(std::env::current_exe()?.as_os_str());
        let parameters = HSTRING::from(format!(
            "--display-helper {} {slot} {nonce}",
            std::process::id()
        ));
        // All string buffers stay live through ShellExecuteExW. No child window is opened.
        unsafe {
            let stop = OwnedHandle::from_raw_handle(CreateEventW(None, true, false, &stop_name)?.0);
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
                stop,
                ready,
                process,
            })
        }
    }

    pub(crate) fn ready(&self) -> Result<bool> {
        // These are owned event and process handles. Poll without blocking the UI.
        unsafe {
            let process = HANDLE(self.process.as_raw_handle());
            match WaitForSingleObject(process, 0) {
                WAIT_TIMEOUT => {}
                WAIT_OBJECT_0 => {
                    let mut code = 0;
                    GetExitCodeProcess(process, &mut code)?;
                    if code as i32 == DRIVER_PACKAGE_REJECTED.0 {
                        return Err(Error::new(
                            DRIVER_PACKAGE_REJECTED,
                            "Windows rechazó el controlador de prueba. Revisa su firma antes de extender.",
                        ));
                    }
                    return Err(Error::new(
                        E_FAIL,
                        format!(
                            "No se pudo mantener la pantalla virtual. Código de Windows: {code:#010x}."
                        ),
                    ));
                }
                _ => return Err(Error::from_thread()),
            }
            match WaitForSingleObject(HANDLE(self.ready.as_raw_handle()), 0) {
                WAIT_OBJECT_0 => Ok(true),
                WAIT_TIMEOUT => Ok(false),
                _ => Err(Error::from_thread()),
            }
        }
    }
}

impl Drop for DisplayProcess {
    fn drop(&mut self) {
        let _ = unsafe { SetEvent(HANDLE(self.stop.as_raw_handle())) };
    }
}

fn event_names(nonce: &str) -> (HSTRING, HSTRING) {
    (
        HSTRING::from(format!(r"Local\Zenden-display-{nonce}-stop")),
        HSTRING::from(format!(r"Local\Zenden-display-{nonce}-ready")),
    )
}

pub(crate) fn run_helper(pid: &str, slot: &str, nonce: &str) -> Result<()> {
    let pid = pid
        .parse::<u32>()
        .ok()
        .filter(|&id| id != 0)
        .ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
    let slot = match slot {
        "1" => 1,
        "2" => 2,
        _ => return Err(Error::from_hresult(E_INVALIDARG)),
    };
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
    let exits = [HANDLE(parent.as_raw_handle()), HANDLE(stop.as_raw_handle())];
    // Cancel if the original desktop exited or stopped, even during driver preparation.
    if unsafe { WaitForMultipleObjects(&exits, false, 0) } != WAIT_TIMEOUT {
        return Ok(());
    }
    stage_embedded_package()?;
    if unsafe { WaitForMultipleObjects(&exits, false, 0) } != WAIT_TIMEOUT {
        return Ok(());
    }
    let device = VirtualDisplay::create(slot)?;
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
    unsafe { SetEvent(HANDLE(ready.as_raw_handle()))? };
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
    pub(crate) fn create(slot: u8) -> Result<Self> {
        let result = Box::new(OnceLock::new());
        let (instance, description) = if slot == 1 {
            (w!("AndroidDisplay1"), w!("Zenden Android Display 1"))
        } else {
            (w!("AndroidDisplay2"), w!("Zenden Android Display 2"))
        };
        let create = SW_DEVICE_CREATE_INFO {
            cbSize: size_of::<SW_DEVICE_CREATE_INFO>() as u32,
            pszInstanceId: instance,
            pszzHardwareIds: w!("Root\\IddSampleDriver\0"),
            pszDeviceDescription: description,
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
