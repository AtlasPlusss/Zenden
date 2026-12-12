#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod codec;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod live;
#[cfg(windows)]
mod preview;

#[cfg(windows)]
fn main() {
    if let Err(error) = desktop::run() {
        desktop::show_startup_error(error.code());
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The Zenden capture diagnostic requires Windows.");
    std::process::exit(1);
}
