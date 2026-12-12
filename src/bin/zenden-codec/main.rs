#[cfg(windows)]
#[path = "../../codec.rs"]
mod codec;
#[cfg(windows)]
mod media;

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    media::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The codec diagnostic requires Windows Media Foundation.");
    std::process::exit(1);
}
