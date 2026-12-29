#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod android_adb;
#[cfg(windows)]
mod android_usb;
#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod codec;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod gpu_video;
#[cfg(windows)]
mod lan;
#[cfg(windows)]
mod live;
#[cfg(windows)]
#[allow(dead_code)]
mod peer;
#[cfg(windows)]
mod preview;
#[cfg(windows)]
mod private_pipe;
#[cfg(windows)]
mod receiver;
#[cfg(windows)]
mod virtual_display;

/// Asks NVIDIA Optimus to run Zenden on the discrete GPU, the only way its
/// hardware encoder activates on hybrid laptops.
#[cfg(windows)]
#[unsafe(no_mangle)]
#[used]
pub static NvOptimusEnablement: u32 = 1;

#[cfg(windows)]
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [mode, pid, nonce] = args.as_slice()
        && mode == "--display-helper"
    {
        let code =
            virtual_display::run_helper(pid, nonce).map_or_else(|error| error.code().0, |()| 0);
        std::process::exit(code);
    }
    let result = match args.as_slice() {
        [] => desktop::run(desktop::Mode::AndroidSetup),
        [mode] if mode == "--android-extend" => desktop::run(desktop::Mode::AndroidSetup),
        [mode] if mode == "--capture" => desktop::run(desktop::Mode::Capture),
        [mode] if mode == "--receive-local-pipe" => desktop::run(desktop::Mode::PrivateReceiver),
        [mode, port, slot] if mode == "--android-usb" => {
            android_usb::Target::from_environment(port, slot)
                .and_then(|target| desktop::run(desktop::Mode::AndroidUsb(target)))
        }
        [mode, port] if mode == "--receive-synthetic" => port
            .parse::<u16>()
            .map_err(|_| {
                windows::core::Error::new(
                    windows::Win32::Foundation::E_INVALIDARG,
                    "Expected a loopback port",
                )
            })
            .and_then(|port| desktop::run(desktop::Mode::SyntheticReceiver(port))),
        _ => Err(windows::core::Error::new(
            windows::Win32::Foundation::E_INVALIDARG,
            "Usage: zenden [--receive-synthetic <port> | --android-usb <forwarded-port> <slot>]",
        )),
    };
    if let Err(error) = result {
        desktop::show_startup_error(error.code());
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The Zenden capture diagnostic requires Windows.");
    std::process::exit(1);
}
