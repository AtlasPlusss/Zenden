use std::ffi::c_void;
use std::mem::size_of;
use std::sync::OnceLock;
use windows::Win32::Devices::Enumeration::Pnp::{
    HSWDEVICE, SW_DEVICE_CREATE_INFO, SWDeviceCapabilitiesDriverRequired,
    SWDeviceCapabilitiesRemovable, SwDeviceClose, SwDeviceCreate,
};
use windows::core::{HRESULT, PCWSTR, Result, w};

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
