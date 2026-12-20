use std::io::{self, Read};

pub fn generated_data(len: usize) -> Vec<u8> {
    (0..=u8::MAX).cycle().take(len).collect()
}

pub struct CountingReader<'a, F> {
    data: &'a [u8],
    chunk_size: F,
    pub bytes: usize,
    pub interrupts: usize,
}

impl<'a, F: FnMut() -> usize> CountingReader<'a, F> {
    pub fn new(data: &'a [u8], chunk_size: F) -> Self {
        Self {
            data,
            chunk_size,
            bytes: 0,
            interrupts: 0,
        }
    }
}

impl<F: FnMut() -> usize> Read for CountingReader<'_, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.bytes > 0 && self.interrupts > 0 {
            self.interrupts -= 1;
            return Err(io::ErrorKind::Interrupted.into());
        }
        let limit = buf.len().min((self.chunk_size)());
        let n = self.data.read(&mut buf[..limit])?;
        self.bytes += n;
        Ok(n)
    }
}

pub struct FailingReader;

impl Read for FailingReader {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::ErrorKind::InvalidData.into())
    }
}
