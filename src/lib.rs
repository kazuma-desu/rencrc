//! Streaming IEEE CRC32 calculation.

pub mod files;
pub mod jobs;
pub mod sfv;
pub mod tags;

use std::io::{self, Read};

fn unit(bytes: u64) -> (f64, &'static str) {
    match bytes {
        0..1_000 => (1., "B"),
        1_000..1_000_000 => (1e3, "KB"),
        1_000_000..1_000_000_000 => (1e6, "MB"),
        _ => (1e9, "GB"),
    }
}

/// A size in decimal units: 1 GB is 1,000 MB.
pub fn size(bytes: u64) -> String {
    let (scale, unit) = unit(bytes);
    let digits = usize::from(scale > 1.);
    format!("{:.digits$} {unit}", bytes as f64 / scale)
}

/// Bytes done out of `total`, both in the unit that suits the total.
pub fn size_progress(bytes: u64, total: u64) -> String {
    let (scale, unit) = unit(total);
    let digits = usize::from(scale > 1.);
    format!(
        "{:.digits$} / {:.digits$} {unit}",
        bytes as f64 / scale,
        total as f64 / scale
    )
}

/// Calculates the IEEE CRC32 of all bytes from the current position to EOF.
///
/// # Errors
/// Retries interrupted reads and returns any other read error without a checksum.
pub fn calculate(reader: impl Read) -> io::Result<u32> {
    stream(reader, &mut vec![0; 1024 * 1024], |_| Ok(()))
}

fn stream(
    mut reader: impl Read,
    buffer: &mut [u8],
    mut progress: impl FnMut(u64) -> io::Result<()>,
) -> io::Result<u32> {
    let mut hasher = crc32fast::Hasher::new();
    let mut bytes = 0;
    loop {
        progress(bytes)?;
        match reader.read(buffer) {
            Ok(0) => return Ok(hasher.finalize()),
            Ok(n) => {
                hasher.update(&buffer[..n]);
                bytes += n as u64;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;

#[cfg(test)]
mod tests {
    use super::common::{CountingReader, FailingReader, generated_data};
    use super::*;

    #[test]
    fn sizes_use_decimal_units() {
        assert_eq!(size(999), "999 B");
        assert_eq!(size(1_500), "1.5 KB");
        assert_eq!(size(640_000_000), "640.0 MB");
        assert_eq!(size_progress(9, 9), "9 / 9 B");
        assert_eq!(size_progress(340_000_000, 12_000_000_000), "0.3 / 12.0 GB");
    }

    #[test]
    fn stream_vectors() -> io::Result<()> {
        assert_eq!(calculate(io::empty())?, 0);
        let standard = &b"123456789"[..];
        assert_eq!(calculate(standard)?, 0xcbf4_3926);
        let mut single = CountingReader::new(standard, || 1);
        assert_eq!(calculate(&mut single)?, 0xcbf4_3926);
        assert_eq!(single.bytes, 9);

        // Python: binascii.crc32(bytes(range(256)) * 8192 + b"\x00\x01\x02")
        let data = generated_data(2 * 1024 * 1024 + 3);
        assert_eq!(calculate(&data[..])?, 0x1d43_a279);
        let mut seed = 42_u32;
        let mut chunks = CountingReader::new(&data, || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            1 + usize::from(seed.to_be_bytes()[0]) * 257
        });
        chunks.interrupts = 3;
        assert_eq!(calculate(&mut chunks)?, 0x1d43_a279);
        assert_eq!(chunks.bytes, data.len());
        Ok(())
    }

    #[test]
    fn stream_fault() {
        let reader = (&b"partial"[..]).chain(FailingReader);
        assert_eq!(
            calculate(reader).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
