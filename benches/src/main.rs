use rencrc::jobs::{Job, Operation, run};
use std::error::Error;
use std::sync::atomic::AtomicBool;
use std::{env, fs, io};

fn counter(file: &str, key: &str) -> Option<u64> {
    fs::read_to_string(file)
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix(key))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn reads() -> Option<u64> {
    counter("/proc/self/io", "read_bytes:")
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [dir, buffer, workers] = args.as_slice() else {
        return Err("usage: rencrc-bench DIR BUFFER_BYTES WORKERS".into());
    };
    let mut job = Job::new(Operation::Calculate, vec![dir.into()]);
    job.buffer_size = buffer.to_str().ok_or("invalid buffer")?.parse()?;
    job.workers = workers.to_str().ok_or("invalid workers")?.parse()?;
    let before = reads();
    let report = run(job, &AtomicBool::new(false), |_| {});
    let storage = reads().zip(before).and_then(|(a, b)| a.checked_sub(b));
    if report.exit_code != 0 {
        return Err(format!("calculation failed: {:?}", report.summary).into());
    }
    let mut rows = Vec::with_capacity(report.results.len());
    for row in &report.results {
        let name = row.path.file_name().ok_or("missing filename")?;
        let crc = row.calculated.ok_or("missing checksum")?;
        rows.push((
            name.to_str().ok_or("invalid fixture name")?,
            row.bytes,
            format!("{crc:08X}"),
        ));
    }
    let output = serde_json::to_string(&rows)?;
    let peak = counter("/proc/self/status", "VmHWM:").ok_or("missing peak RSS")?;
    println!("{output}");
    serde_json::to_writer(io::stdout().lock(), &(storage, peak))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::{self, Read};

    struct Delayed(&'static [u8]);

    impl Read for Delayed {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            std::thread::sleep(std::time::Duration::from_millis(25));
            let limit = out.len().min(2);
            self.0.read(&mut out[..limit])
        }
    }

    #[test]
    fn delayed_short_reads_preserve_tail() -> io::Result<()> {
        assert_eq!(rencrc::calculate(Delayed(b"123456789"))?, 0xcbf4_3926);
        Ok(())
    }
}
