//! Private Linux season benchmark runner.

mod gpu;

use crc32fast::Hasher;
use gpu::{BLOCK, CHUNK, Gpu, Worker};
use rencrc::files::{Options, Snapshot, select};
use serde_json::json;
use std::error::Error;
use std::fs::{File, Metadata};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{env, fs, thread};

const WORKERS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Season,
    Split,
    DeviceLoss,
}

fn counter(file: &str, key: &str) -> io::Result<u64> {
    fs::read_to_string(file)?
        .lines()
        .find_map(|line| line.strip_prefix(key))
        .and_then(|rest| rest.split_whitespace().next())
        .ok_or_else(|| io::Error::other(format!("missing {key}")))?
        .parse()
        .map_err(io::Error::other)
}

fn restart(path: &Path, before: &Metadata) -> io::Result<u32> {
    let identity = |m: &Metadata| {
        (
            m.dev(),
            m.ino(),
            m.len(),
            m.ctime(),
            m.ctime_nsec(),
            m.mtime(),
            m.mtime_nsec(),
        )
    };
    let (_, crc) = Snapshot::read(path, |file| {
        if identity(&file.metadata()?) != identity(before) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "source changed"));
        }
        eprintln!(
            "warning: device loss, restarting {} once on CPU from byte zero",
            path.to_string_lossy().escape_default()
        );
        rencrc::calculate(file)
    })?;
    Ok(crc)
}

struct Reader<'a> {
    gpu: &'a Gpu,
    worker: Worker<'a>,
    buffer: Vec<u8>,
    mode: Mode,
}

impl Reader<'_> {
    fn hash(&mut self, mut file: &File) -> io::Result<Hasher> {
        let mut state = Hasher::new();
        let mut seed = 20_261_221_u32;
        while !self.gpu.lost() {
            let limit = if self.mode == Mode::Split {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                usize::from(seed.to_le_bytes()[3]) * 509 + 1
            } else {
                self.buffer.len()
            };
            let n = match file.read(&mut self.buffer[..limit]) {
                Ok(0) => return Ok(state),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            // Only the transfer is word aligned. Never hash the padding.
            let len = u32::try_from(n).map_err(io::Error::other)?;
            self.worker
                .append(&self.buffer[..n.next_multiple_of(4)], len, &mut state)?;
            if self.mode == Mode::DeviceLoss {
                self.gpu.inject_loss()?;
            }
        }
        Err(io::Error::other("GPU device lost"))
    }

    fn calculate(&mut self, path: &Path, fallbacks: &AtomicUsize) -> io::Result<(u64, u32)> {
        let (_, result) = Snapshot::read(path, |file| {
            let before = file.metadata()?;
            let hash = self.hash(file);
            let crc = if self.gpu.lost() {
                fallbacks.fetch_add(1, Ordering::SeqCst);
                restart(path, &before)?
            } else {
                let hash = hash?;
                if hash.total_len() != before.len() {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                hash.finalize()
            };
            Ok((before.len(), crc))
        })?;
        Ok(result)
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [dir, receipt, options @ ..] = args.as_slice() else {
        return Err("usage: rencrc-gpu DIR RECEIPT [--split|--device-loss]".into());
    };
    let mode = match options {
        [] => Mode::Season,
        [flag] if flag == "--split" => Mode::Split,
        [flag] if flag == "--device-loss" => Mode::DeviceLoss,
        _ => return Err("invalid GPU option".into()),
    };
    let reads = || counter("/proc/self/io", "read_bytes:");
    let before = reads()?;
    let selection = select([dir], Options::default());
    let files = selection.files;
    if !selection.errors.is_empty()
        || files.is_empty()
        || (mode == Mode::DeviceLoss && files.len() != 1)
    {
        return Err("expected readable GPU fixtures".into());
    }
    let gpu = Gpu::open()?;
    let adapter = gpu.adapter();
    let workers = WORKERS.min(files.len());
    let fallbacks = AtomicUsize::new(0);
    let mut results = vec![(0, 0); files.len()];
    let jobs = Mutex::new(files.iter().zip(&mut results));
    thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..workers {
            handles.push(scope.spawn(|| -> io::Result<()> {
                let mut reader = Reader {
                    gpu: &gpu,
                    worker: Worker::new(&gpu),
                    buffer: vec![0; usize::try_from(CHUNK).map_err(io::Error::other)?],
                    mode,
                };
                loop {
                    let job = jobs
                        .lock()
                        .map_err(|_| io::Error::other("queue poisoned"))?
                        .next();
                    let Some((path, row)) = job else {
                        return Ok(());
                    };
                    *row = reader.calculate(path, &fallbacks)?;
                }
            }));
        }
        for handle in handles {
            handle
                .join()
                .map_err(|_| io::Error::other("worker failed"))??;
        }
        Ok::<_, io::Error>(())
    })?;
    let storage = reads()?.checked_sub(before);
    let mut rows = Vec::with_capacity(files.len());
    for (path, (len, crc)) in files.iter().zip(results) {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("invalid fixture name")?;
        rows.push((name, len, format!("{crc:08X}")));
    }
    serde_json::to_writer(
        File::create_new(receipt)?,
        &json!({
            "adapter": adapter, "workers": workers, "chunk_bytes": CHUNK, "block_bytes": BLOCK,
            "gpu_bytes": gpu.bytes.load(Ordering::SeqCst),
            "dispatches": gpu.dispatches.load(Ordering::SeqCst),
            "lost": gpu.lost(), "fallbacks": fallbacks.load(Ordering::SeqCst),
        }),
    )?;
    let output = serde_json::to_string(&rows)?;
    let peak = counter("/proc/self/status", "VmHWM:")?;
    println!("{output}");
    serde_json::to_writer(io::stdout().lock(), &(storage, peak))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_restart_refuses_same_length_replacement() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("input");
        fs::write(&path, b"123456789")?;
        let original = path.metadata()?;
        fs::rename(&path, tmp.path().join("original"))?;
        fs::write(&path, b"987654321")?;
        assert_eq!(
            restart(&path, &original).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        tmp.close()
    }
}
