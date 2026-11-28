// Copyright 2026 WHP contributors
// SPDX-License-Identifier: Apache-2.0

//! Privately owned archive bytes, independent of the source file's mapping.

use rustix::mm::{MapFlags, MprotectFlags, ProtFlags, mmap_anonymous, mprotect, munmap};
use std::io::{self, Read};
use std::ptr::NonNull;
use std::slice;

/// A read-only anonymous mapping. The address never escapes the owner and
/// the borrowed bytes cannot outlive it. No file-backed pages are exposed.
pub(crate) struct ArchiveMapping {
    ptr: NonNull<u8>,
    len: usize,
}

impl ArchiveMapping {
    pub(crate) fn read_from(mut reader: impl Read, length: u64) -> io::Result<Self> {
        let len = usize::try_from(length)
            .ok()
            .filter(|&len| len != 0 && len <= isize::MAX as usize)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid archive length"))?;

        // SAFETY: a null address requests a fresh mapping, with no fixed
        // placement. Anonymous private pages are initialized to zero.
        let address = unsafe {
            mmap_anonymous(
                std::ptr::null_mut(),
                len,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::PRIVATE,
            )?
        };
        let Some(ptr) = NonNull::new(address.cast::<u8>()) else {
            // SAFETY: this is the address and length returned by mmap.
            let _ = unsafe { munmap(address, len) };
            return Err(io::Error::other("archive mapping returned a null address"));
        };
        // Establish ownership before doing fallible reads or protection changes.
        let mapping = Self { ptr, len };
        {
            // SAFETY: the mapping is uniquely owned, writable, initialized,
            // non-null, and its length fits the Rust slice size limit.
            let bytes = unsafe { slice::from_raw_parts_mut(mapping.ptr.as_ptr(), len) };
            reader.read_exact(bytes)?;
        }
        // Reject size changes during loading rather than silently hashing
        // a prefix or touching pages beyond the source's new end.
        let mut extra = [0u8; 1];
        match reader.read_exact(&mut extra) {
            Ok(()) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "archive grew while being read",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {}
            Err(error) => return Err(error),
        }

        // SAFETY: the whole owned mapping is live and there are no outstanding
        // mutable or shared references to its bytes.
        unsafe { mprotect(mapping.ptr.as_ptr().cast(), len, MprotectFlags::READ)? };
        Ok(mapping)
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        // SAFETY: only a successful, read-only initialized mapping is returned
        // by read_from; its address and length remain valid until Drop.
        unsafe { slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }
}

impl Drop for ArchiveMapping {
    fn drop(&mut self) {
        // SAFETY: this owner holds the original allocation, and all borrows
        // have ended. Release even when a read or mprotect failed.
        if let Err(error) = unsafe { munmap(self.ptr.as_ptr().cast(), self.len) } {
            log::warn!("failed to release archive mapping: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ArchiveMapping;
    use std::io::{ErrorKind, Seek, Write};

    #[test]
    fn test_archive_mapping_snapshot_survives_truncation() {
        let mut file = tempfile::tempfile().unwrap();
        let contents = vec![0x5a; 128 * 1024 + 7];
        file.write_all(&contents).unwrap();
        file.rewind().unwrap();
        let snapshot = ArchiveMapping::read_from(&mut file, contents.len() as u64).unwrap();
        file.set_len(0).unwrap();
        assert_eq!(snapshot.as_bytes(), contents.as_slice());
    }

    #[test]
    fn test_archive_mapping_rejects_invalid_lengths_and_short_reads() {
        for length in [0, u64::MAX] {
            let error = ArchiveMapping::read_from(&b"x"[..], length).err().unwrap();
            assert_eq!(error.kind(), ErrorKind::InvalidData);
        }
        let error = ArchiveMapping::read_from(&b"short"[..], 9).err().unwrap();
        assert_eq!(error.kind(), ErrorKind::UnexpectedEof);
        let error = ArchiveMapping::read_from(&b"longer"[..], 3).err().unwrap();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
    }
}
