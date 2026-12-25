//! Receiving a file the other device writes: `Write`, then chunks, then
//! `WriteDone`. Kept apart from the request loop because a write owns the
//! connection until its last chunk.

use std::io::{BufReader, Seek, SeekFrom, Write};
use std::net::TcpStream;
use std::sync::Mutex;

use crate::proto::{self, Message};
use crate::session::{reply, Shared};

/// Receives `WriteChunk`s until `WriteDone` and stores them under a root.
/// When `offset > 0`, seeks to `offset` to resume a partial write.
/// A refused write still drains its chunks so the next message is a request.
pub(crate) fn receive_write(
    shared: &Shared,
    input: &mut BufReader<TcpStream>,
    out: &Mutex<TcpStream>,
    path: String,
    size: u64,
    offset: u64,
) -> Result<(), String> {
    let mut error: Option<String> = None;
    let mut file = None;
    if !shared
        .allow_write
        .load(std::sync::atomic::Ordering::SeqCst)
    {
        error = Some("writing is not allowed on this device".to_string());
    } else if offset > size {
        error = Some("offset exceeds announced file size".to_string());
    } else {
        match crate::paths::resolve_create(&shared.roots, &path) {
            Ok(target) => {
                let opened = target
                    .parent()
                    .map_or(Ok(()), |parent| {
                        std::fs::create_dir_all(parent)
                            .map_err(|e| format!("cannot create {}: {e}", parent.display()))
                    })
                    .and_then(|()| {
                        let mut f = if offset > 0 {
                            std::fs::OpenOptions::new()
                                .create(true)
                                .write(true)
                                .open(&target)
                                .map_err(|e| format!("cannot open {}: {e}", target.display()))?
                        } else {
                            std::fs::File::create(&target)
                                .map_err(|e| format!("cannot create {}: {e}", target.display()))?
                        };
                        if offset > 0 {
                            f.seek(SeekFrom::Start(offset))
                                .map_err(|e| format!("cannot seek {}: {e}", target.display()))?;
                        }
                        Ok(f)
                    });
                match opened {
                    Ok(opened) => file = Some(opened),
                    Err(message) => error = Some(message),
                }
            }
            Err(message) => error = Some(message),
        }
    }

    let mut written = offset;
    loop {
        match proto::recv(input).map_err(|error| error.to_string())? {
            Some(Message::WriteChunk { data }) => {
                if error.is_some() {
                    continue;
                }
                match proto::decode_bytes(&data) {
                    Ok(bytes) => {
                        if written + bytes.len() as u64 > size {
                            error = Some("more bytes than announced".to_string());
                            continue;
                        }
                        match file.as_mut().map(|file| file.write_all(&bytes)) {
                            Some(Ok(())) => written += bytes.len() as u64,
                            Some(Err(failed)) => error = Some(failed.to_string()),
                            None => error = Some("no open file".to_string()),
                        }
                    }
                    Err(message) => error = Some(message),
                }
            }
            Some(Message::WriteDone { .. }) => break,
            Some(other) => {
                return Err(format!("unexpected {} during a write", other.kind()));
            }
            None => return Ok(()),
        }
    }
    if error.is_none() && written != size {
        error = Some(format!("expected {size} bytes, got {written}"));
    }
    match error {
        Some(message) => reply(out, &Message::Error { message }),
        None => reply(out, &Message::WriteDone { path }),
    }
}
