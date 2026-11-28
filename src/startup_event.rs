// Copyright 2026 WHP contributors
// SPDX-License-Identifier: Apache-2.0

//! Synchronous Unix daemon startup notification; the server's async I/O
//! remains owned by Tokio.

use crate::errors::*;
use crate::server::ServerStartup;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::{Duration, Instant};

// The startup reply carries only an address, a status, or an error string.
// Bound allocation before trusting the length prefix.
const MAX_STARTUP_FRAME: usize = 1024 * 1024;

struct Budget {
    start: Instant,
    timeout: Duration,
}

impl Budget {
    fn new(timeout: Duration) -> Self {
        Self {
            start: Instant::now(),
            timeout,
        }
    }

    fn remaining(&self) -> io::Result<Duration> {
        let remaining = self.timeout.saturating_sub(self.start.elapsed());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "sccache startup notification timed out",
            ));
        }
        Ok(remaining)
    }
}

fn wait_readable(fd: &impl AsFd, budget: &Budget) -> io::Result<PollFlags> {
    loop {
        // Some Unix implementations limit poll to signed-int milliseconds.
        // Longer configured budgets can be served by several bounded waits.
        let duration = budget.remaining()?.min(Duration::from_secs(3600));
        let timeout = Timespec::try_from(duration)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid poll timeout"))?;
        let mut fds = [PollFd::new(fd, PollFlags::IN)];
        match poll(&mut fds, Some(&timeout)) {
            Ok(0) | Err(Errno::INTR) => continue,
            Ok(_) => {
                budget.remaining()?;
                let events = fds[0].revents();
                if events.contains(PollFlags::NVAL) {
                    return Err(io::Error::other("invalid startup notification descriptor"));
                }
                if events.intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR) {
                    return Ok(events);
                }
                return Err(io::Error::other("unexpected startup notification event"));
            }
            Err(error) => return Err(error.into()),
        }
    }
}

fn accept(listener: &UnixListener, budget: &Budget) -> io::Result<UnixStream> {
    loop {
        let events = wait_readable(listener, budget)?;
        if !events.contains(PollFlags::IN) {
            return Err(io::Error::other("startup listener closed or failed"));
        }
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(true)?;
                return Ok(stream);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if events.intersects(PollFlags::ERR | PollFlags::HUP) {
                    return Err(io::Error::other("startup listener closed or failed"));
                }
            }
            Err(error) => return Err(error),
        }
    }
}

fn read_exact(stream: &mut UnixStream, mut bytes: &mut [u8], budget: &Budget) -> io::Result<()> {
    while !bytes.is_empty() {
        let events = wait_readable(stream, budget)?;
        // HUP can accompany IN: consume any buffered bytes before EOF.
        match stream.read(bytes) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "incomplete sccache startup notification",
                ));
            }
            Ok(n) => bytes = &mut bytes[n..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if events.intersects(PollFlags::ERR | PollFlags::HUP) {
                    return Err(io::Error::other("startup notification socket closed or failed"));
                }
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn read_frame(stream: &mut UnixStream, budget: &Budget) -> io::Result<Vec<u8>> {
    let mut prefix = [0; 4];
    read_exact(stream, &mut prefix, budget)?;
    let len = u32::from_be_bytes(prefix) as usize;
    if len == 0 || len > MAX_STARTUP_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid sccache startup notification length",
        ));
    }
    let mut frame = vec![0; len];
    read_exact(stream, &mut frame, budget)?;
    Ok(frame)
}

pub(crate) fn receive(listener: &UnixListener, timeout: Duration) -> Result<ServerStartup> {
    let budget = Budget::new(timeout);
    let frame = accept(listener, &budget).and_then(|mut stream| read_frame(&mut stream, &budget));
    match frame {
        Ok(frame) => Ok(bincode::deserialize(&frame)?),
        Err(error) if error.kind() == io::ErrorKind::TimedOut => Ok(ServerStartup::TimedOut),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn pair() -> (UnixStream, UnixStream) {
        let (reader, writer) = UnixStream::pair().unwrap();
        reader.set_nonblocking(true).unwrap();
        (reader, writer)
    }

    #[test]
    fn test_startup_event_frame_and_hangup() {
        let (mut reader, mut writer) = pair();
        let status = ServerStartup::Ok { addr: "fixture".into() };
        crate::util::write_length_prefixed_bincode(&mut writer, status).unwrap();
        drop(writer);
        let frame = read_frame(&mut reader, &Budget::new(Duration::from_secs(2))).unwrap();
        let status: ServerStartup = bincode::deserialize(&frame).unwrap();
        assert!(matches!(status, ServerStartup::Ok { addr } if addr == "fixture"));
    }

    #[test]
    fn test_startup_event_partial_frame_times_out() {
        let (mut reader, mut writer) = pair();
        writer.write_all(&[0, 0, 0, 4, 1]).unwrap();
        let error = read_frame(&mut reader, &Budget::new(Duration::from_millis(30))).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn test_startup_event_truncated_and_invalid_frames() {
        let (mut reader, mut writer) = pair();
        writer.write_all(&[0, 0]).unwrap();
        drop(writer);
        let error = read_frame(&mut reader, &Budget::new(Duration::from_secs(2))).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);

        for len in [0, MAX_STARTUP_FRAME as u32 + 1] {
            let (mut reader, mut writer) = pair();
            writer.write_all(&len.to_be_bytes()).unwrap();
            let error = read_frame(&mut reader, &Budget::new(Duration::from_secs(2))).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn test_startup_event_listener() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sock");
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        assert!(matches!(
            receive(&listener, Duration::from_millis(30)).unwrap(),
            ServerStartup::TimedOut
        ));

        let mut writer = UnixStream::connect(&path).unwrap();
        crate::util::write_length_prefixed_bincode(&mut writer, ServerStartup::AddrInUse).unwrap();
        assert!(matches!(
            receive(&listener, Duration::from_secs(2)).unwrap(),
            ServerStartup::AddrInUse
        ));
    }
}
