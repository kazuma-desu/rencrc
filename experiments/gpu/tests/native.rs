//! Exercise the full Linux Vulkan process, never a software adapter.

use std::error::Error;
use std::process::Command;
use std::{fs, io};

#[test]
fn radeon_returns_ordered_finalized_crcs_for_short_reads() -> Result<(), Box<dyn Error>> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("inputs");
    fs::create_dir(&dir)?;
    let mut expected = vec![];
    let data: Vec<_> = (0..=250_u8).cycle().take((8 << 20) + 3).collect();
    let sizes = [0, 1, 2, 3, 4, 1023, 1024, 1025, 65535, 65536, 65537];
    for size in sizes.into_iter().chain([data.len()]) {
        let name = format!("{size:08}.mkv");
        let bytes = &data[..size];
        fs::write(dir.join(&name), bytes)?;
        let crc = rencrc::calculate(bytes)?;
        expected.push((name, size, format!("{crc:08X}")));
    }
    let receipt = tmp.path().join("device.json");
    let output = Command::new(env!("CARGO_BIN_EXE_rencrc-gpu"))
        .arg(&dir)
        .arg(&receipt)
        .arg("--split")
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    let rows = stdout
        .lines()
        .next()
        .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
    assert_eq!(rows, serde_json::to_string(&expected)?);
    let device: serde_json::Value = serde_json::from_slice(&fs::read(receipt)?)?;
    assert_eq!(device["adapter"]["backend"], "Vulkan");
    assert_eq!(device["fallbacks"], 0);
    assert_eq!(
        device["gpu_bytes"],
        expected.iter().map(|r| r.1).sum::<usize>()
    );
    tmp.close()?;
    Ok(())
}
