//! In-memory pipes backed by bounded channels.
//!
//! Used to stream work done on a worker thread (archive entries, generated
//! zip files) into an HTTP response body, with backpressure: the producer
//! blocks when the client is slow instead of buffering the whole file.

use std::io::{self, Read, Write};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

const CHUNK: usize = 64 * 1024;

pub struct ChannelReader {
    rx: Receiver<io::Result<Vec<u8>>>,
    current: Vec<u8>,
    pos: usize,
    failed: bool,
}

impl Read for ChannelReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.failed {
            return Err(io::Error::other("producer failed"));
        }
        if self.pos >= self.current.len() {
            match self.rx.recv() {
                Ok(Ok(chunk)) => {
                    self.current = chunk;
                    self.pos = 0;
                }
                Ok(Err(error)) => {
                    self.failed = true;
                    return Err(error);
                }
                Err(_) => return Ok(0),
            }
        }
        let available = &self.current[self.pos..];
        let n = available.len().min(out.len());
        out[..n].copy_from_slice(&available[..n]);
        self.pos += n;
        Ok(n)
    }
}

pub struct ChannelWriter {
    tx: SyncSender<io::Result<Vec<u8>>>,
    buffer: Vec<u8>,
    closed: bool,
}

impl ChannelWriter {
    /// Sends an error to the reader; the pipe then reports it and stops.
    pub fn fail(&mut self, error: io::Error) {
        if self.closed {
            return;
        }
        self.closed = true;
        if !self.buffer.is_empty() {
            let chunk = std::mem::take(&mut self.buffer);
            let _ = self.tx.send(Ok(chunk));
        }
        let _ = self.tx.send(Err(error));
    }

    fn send(&mut self, chunk: Vec<u8>) -> io::Result<()> {
        if self.closed {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "reader gone"));
        }
        self.tx
            .send(Ok(chunk))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "reader gone"))
    }
}

impl Write for ChannelWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(data);
        if self.buffer.len() >= CHUNK {
            let chunk = std::mem::take(&mut self.buffer);
            self.send(chunk)?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.buffer.is_empty() {
            let chunk = std::mem::take(&mut self.buffer);
            self.send(chunk)?;
        }
        Ok(())
    }
}

impl Drop for ChannelWriter {
    fn drop(&mut self) {
        if !self.closed && !self.buffer.is_empty() {
            let chunk = std::mem::take(&mut self.buffer);
            let _ = self.tx.send(Ok(chunk));
        }
    }
}

/// Creates a writer/reader pair with room for `capacity` chunks.
pub fn pipe(capacity: usize) -> (ChannelWriter, ChannelReader) {
    let (tx, rx) = sync_channel(capacity.max(1));
    (
        ChannelWriter {
            tx,
            buffer: Vec::new(),
            closed: false,
        },
        ChannelReader {
            rx,
            current: Vec::new(),
            pos: 0,
            failed: false,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_between_threads() {
        let (mut writer, mut reader) = pipe(2);
        let producer = std::thread::spawn(move || {
            writer.write_all(b"hello ").unwrap();
            writer.write_all(b"world").unwrap();
        });
        let mut out = Vec::new();
        reader.read_to_end(&mut out).unwrap();
        producer.join().unwrap();
        assert_eq!(out, b"hello world");
    }

    #[test]
    fn propagates_errors() {
        let (mut writer, mut reader) = pipe(1);
        let producer = std::thread::spawn(move || {
            writer.write_all(b"partial").unwrap();
            writer.fail(io::Error::other("boom"));
        });
        let mut out = Vec::new();
        let result = reader.read_to_end(&mut out);
        producer.join().unwrap();
        assert!(result.is_err());
        assert_eq!(out, b"partial");
    }
}
