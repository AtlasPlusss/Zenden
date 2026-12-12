use std::ffi::c_void;
use std::fs;
use std::io;
use std::mem::size_of;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use windows::Win32::Devices::Enumeration::Pnp::{
    HSWDEVICE, SW_DEVICE_CREATE_INFO, SWDeviceCapabilitiesDriverRequired,
    SWDeviceCapabilitiesRemovable, SwDeviceClose, SwDeviceCreate,
};
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::core::{HRESULT, PCWSTR, Result, w};

mod package {
    include!(concat!(env!("OUT_DIR"), "/test_driver.rs"));
}

pub(crate) fn stage_embedded_package() -> Result<()> {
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
    let install = (|| -> io::Result<()> {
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
            return Err(io::Error::other(
                "Windows rechazó el controlador. Usa un Windows de pruebas preparado para su firma.",
            ));
        }
        Ok(())
    })();
    for (name, _) in package::DRIVER {
        let _ = fs::remove_file(directory.join(name));
    }
    let _ = fs::remove_dir(directory);
    Ok(install?)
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
