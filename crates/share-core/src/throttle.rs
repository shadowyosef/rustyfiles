//! Bandwidth limiting for downloads and uploads.
//!
//! A simple paced counter: after every read/write it sleeps until the average
//! rate fits `bytes / rate`. Burst granularity is one buffer.

use std::io::{self, Read};
use std::time::{Duration, Instant};

pub struct Throttle {
    rate: u64,
    start: Instant,
    sent: u64,
}

impl Throttle {
    pub fn new(rate: u64) -> Self {
        Self {
            rate,
            start: Instant::now(),
            sent: 0,
        }
    }

    /// Blocks until `bytes` more may pass. Zero means unlimited.
    pub fn wait(&mut self, bytes: u64) {
        if self.rate == 0 {
            return;
        }
        self.sent += bytes;
        let expected = Duration::from_secs_f64(self.sent as f64 / self.rate as f64);
        let elapsed = self.start.elapsed();
        if expected > elapsed {
            std::thread::sleep(expected - elapsed);
        }
    }
}

/// Reader that never goes faster than `rate` bytes per second.
pub struct Throttled<R> {
    inner: R,
    throttle: Throttle,
}

impl<R: Read> Throttled<R> {
    pub fn new(inner: R, rate: u64) -> Self {
        Self {
            inner,
            throttle: Throttle::new(rate),
        }
    }
}

impl<R: Read> Read for Throttled<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buf)?;
        if read > 0 {
            self.throttle.wait(read as u64);
        }
        Ok(read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn throttles_to_the_rate() {
        let data = vec![0u8; 20_000];
        let start = Instant::now();
        let mut reader = Throttled::new(&data[..], 100_000);
        let mut out = Vec::new();
        reader.read_to_end(&mut out).unwrap();
        assert_eq!(out.len(), 20_000);
        assert!(
            start.elapsed() >= Duration::from_millis(120),
            "{:?}",
            start.elapsed()
        );
    }

    #[test]
    fn zero_rate_is_unlimited() {
        let data = vec![0u8; 1_000_000];
        let start = Instant::now();
        let mut reader = Throttled::new(&data[..], 0);
        let mut out = Vec::new();
        reader.read_to_end(&mut out).unwrap();
        assert!(start.elapsed() < Duration::from_millis(500));
    }
}
