use crate::codec::{Codec, Settings, chroma, convert_bgra, failure, luma};
use std::time::{Duration, Instant};
use windows::core::Result;

const WIDTH: usize = 1280;
const HEIGHT: usize = 720;
const PIXELS: usize = WIDTH * HEIGHT;
const NV12_BYTES: usize = PIXELS * 3 / 2;
const FPS: u32 = 30;
const FRAMES: usize = 30;
const FRAME_TICKS: i64 = 10_000_000 / FPS as i64;
const TARGET_BITRATE: u32 = 4_000_000;

pub(super) fn run() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let settings = Settings {
        width: WIDTH,
        height: HEIGHT,
        fps: FPS,
        bitrate: TARGET_BITRATE,
        low_latency: false,
    };
    let mut codec =
        Codec::new(settings).map_err(|error| format!("Codec configuration: {error}"))?;
    let mut verification = Verification::default();
    let mut bgra = vec![0; PIXELS * 4];
    let mut nv12 = vec![0; NV12_BYTES];
    let mut conversion = Duration::ZERO;
    for sequence in 0..FRAMES {
        fill_pattern(&mut bgra, sequence);
        let started = Instant::now();
        convert_bgra::<WIDTH, HEIGHT>(&bgra, &mut nv12);
        conversion += started.elapsed();
        codec
            .push(&nv12, sequence as i64 * FRAME_TICKS, |timestamp, pixels| {
                verification.frame(timestamp, pixels)
            })
            .map_err(|error| format!("Frame {sequence}: {error}"))?;
    }
    codec
        .finish(|timestamp, pixels| verification.frame(timestamp, pixels))
        .map_err(|error| format!("Codec drain or verification: {error}"))?;
    if !verification.decoded.iter().all(|seen| *seen) || codec.encoded_bytes == 0 {
        return Err(failure("Codec round trip lost frames").into());
    }
    let (encode, decode) = codec.times();
    let rate = codec.encoded_bytes as f64 * 8.0 * f64::from(FPS) / FRAMES as f64;
    println!(
        "Media Foundation H.264 Baseline: {FRAMES} frames, {WIDTH}x{HEIGHT}, {FPS} fps nominal"
    );
    println!(
        "Encoded {} bytes ({:.2} Mbit/s for this sequence, {:.1} Mbit/s target)",
        codec.encoded_bytes,
        rate / 1e6,
        f64::from(TARGET_BITRATE) / 1e6
    );
    println!(
        "Mean per input frame: {:.2} ms BGRA to NV12, {:.2} ms encode, {:.2} ms decode",
        ms_per_frame(conversion),
        ms_per_frame(encode),
        ms_per_frame(decode)
    );
    println!(
        "Verified all decoded timestamps and dimensions. Worst frame mean error: {:.2}/255 luma, {:.2}/255 chroma",
        verification.worst_luma_error, verification.worst_chroma_error
    );
    Ok(())
}

fn ms_per_frame(elapsed: Duration) -> f64 {
    elapsed.as_secs_f64() * 1000.0 / FRAMES as f64
}

#[derive(Default)]
struct Verification {
    decoded: [bool; FRAMES],
    worst_luma_error: f64,
    worst_chroma_error: f64,
}

impl Verification {
    fn frame(&mut self, timestamp: i64, pixels: &[u8]) -> Result<()> {
        if timestamp < 0 || timestamp % FRAME_TICKS != 0 {
            return Err(failure("Decoded sample has an invalid timestamp"));
        }
        let index = (timestamp / FRAME_TICKS) as usize;
        let seen = self
            .decoded
            .get_mut(index)
            .ok_or_else(|| failure("Unexpected decoded frame"))?;
        if *seen {
            return Err(failure("Duplicate decoded timestamp"));
        }

        let absolute_error: u64 = pixels[..PIXELS]
            .iter()
            .enumerate()
            .map(|(position, &actual)| {
                u64::from(actual.abs_diff(luma(pattern(position % WIDTH, position / WIDTH, index))))
            })
            .sum();
        let mean = absolute_error as f64 / PIXELS as f64;
        let chroma_error: u64 = pixels[PIXELS..]
            .chunks_exact(2)
            .enumerate()
            .map(|(position, actual)| {
                // All synthetic color edges are aligned to the 2 × 2 samples.
                let x = position % (WIDTH / 2) * 2;
                let y = position / (WIDTH / 2) * 2;
                let [b, g, r, _] = pattern(x, y, index);
                let expected = chroma([i32::from(b), i32::from(g), i32::from(r)]);
                u64::from(actual[0].abs_diff(expected[0]))
                    + u64::from(actual[1].abs_diff(expected[1]))
            })
            .sum();
        let chroma_mean = chroma_error as f64 / (NV12_BYTES - PIXELS) as f64;
        if mean > 8.0 || chroma_mean > 8.0 {
            return Err(failure("Decoded pixels diverge from the test image"));
        }
        self.worst_luma_error = self.worst_luma_error.max(mean);
        self.worst_chroma_error = self.worst_chroma_error.max(chroma_mean);
        *seen = true;
        Ok(())
    }
}

fn pattern(x: usize, y: usize, sequence: usize) -> [u8; 4] {
    let column = (x + sequence * 16) / 80;
    [
        (column * 37 % 256) as u8,
        ((y / 48) * 23 % 256) as u8,
        ((column * 23 + y / 64 * 31) % 256) as u8,
        255,
    ]
}

fn fill_pattern(bgra: &mut [u8], sequence: usize) {
    for (position, pixel) in bgra.chunks_exact_mut(4).enumerate() {
        pixel.copy_from_slice(&pattern(position % WIDTH, position / WIDTH, sequence));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nv12_conversion_keeps_limited_range_and_uv_order() {
        let mut bgra = vec![0; PIXELS * 4];
        for row in 0..2 {
            for column in 0..4 {
                let color = if column < 2 {
                    [0, 0, 255, 255]
                } else {
                    [255, 255, 255, 255]
                };
                let offset = (row * WIDTH + column) * 4;
                bgra[offset..offset + 4].copy_from_slice(&color);
            }
        }
        let mut converted = vec![0; NV12_BYTES];
        convert_bgra::<WIDTH, HEIGHT>(&bgra, &mut converted);
        assert_eq!(&converted[..5], &[63, 63, 235, 235, 16]);
        assert_eq!(
            &converted[PIXELS..PIXELS + 6],
            &[102, 240, 128, 128, 128, 128]
        );
    }
}
