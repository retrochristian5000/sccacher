// Copyright 2016 Mozilla Foundation
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::cache::{Cache, CacheMode, CacheRead, CacheWrite, GetPathResult, Storage};
use crate::compiler::PreprocessorCacheEntry;
use crate::lru_disk_cache::{Error as LruError, ReadSeek};
use async_trait::async_trait;
use bytes::Bytes;
use std::ffi::OsStr;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::errors::*;

use super::cache::cache_hit_from_raw;
use super::lazy_disk_cache::LazyDiskCache;
use super::utils::normalize_key;
use crate::config::PreprocessorCacheModeConfig;

/// A cache that stores entries at local disk paths.
pub struct DiskCache {
    /// `LruDiskCache` does all the real work here.
    lru: Arc<Mutex<LazyDiskCache>>,
    /// Thread pool to execute disk I/O
    pool: tokio::runtime::Handle,
    preprocessor_cache_mode_config: PreprocessorCacheModeConfig,
    preprocessor_cache: Arc<Mutex<LazyDiskCache>>,
    rw_mode: CacheMode,
    basedirs: Vec<Vec<u8>>,
}

impl DiskCache {
    /// Create a new `DiskCache` rooted at `root`, with `max_size` as the maximum cache size on-disk, in bytes.
    pub fn new<T: AsRef<OsStr>>(
        root: T,
        max_size: u64,
        pool: &tokio::runtime::Handle,
        preprocessor_cache_mode_config: PreprocessorCacheModeConfig,
        rw_mode: CacheMode,
        basedirs: Vec<Vec<u8>>,
    ) -> DiskCache {
        DiskCache {
            lru: Arc::new(Mutex::new(LazyDiskCache::Uninit {
                root: root.as_ref().to_os_string(),
                max_size,
            })),
            pool: pool.clone(),
            preprocessor_cache_mode_config,
            preprocessor_cache: Arc::new(Mutex::new(LazyDiskCache::Uninit {
                root: Path::new(root.as_ref())
                    .join("preprocessor")
                    .into_os_string(),
                max_size,
            })),
            rw_mode,
            basedirs,
        }
    }
}

/// Accept only the lowercase digest spelling produced by util::hex.
/// Do not let case-insensitive volumes alias distinct cache path strings.
fn valid_cache_key(key: &str) -> bool {
    key.len() >= 3
        && key.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Make a path to the cache entry with key `key`.
fn make_key_path(key: &str) -> Result<PathBuf> {
    if !valid_cache_key(key) {
        return Err(anyhow!("Invalid disk cache key"));
    }
    Ok(Path::new(&key[0..1]).join(&key[1..2]).join(key))
}

fn write_preprocessor_cache_entry(
    entry: &PreprocessorCacheEntry,
    output: impl Write,
) -> Result<()> {
    let mut writer = BufWriter::new(output);
    entry.serialize_to(&mut writer)?;
    writer.flush()?;
    Ok(())
}

// The native query is advisory and must run outside the cache lock.
#[cfg(target_os = "macos")]
fn annotate_disk_write_error(error: Error, cache: &Mutex<LazyDiskCache>) -> Error {
    let capacity_error = error.chain().any(|cause| {
        cause.downcast_ref::<std::io::Error>().is_some_and(|io| {
            matches!(io.raw_os_error(), Some(libc::ENOSPC | libc::EDQUOT))
        })
    });
    if !capacity_error {
        return error;
    }
    let root = cache.lock().ok().map(|guard| guard.path().to_owned());
    if let Some(context) = root.as_deref().and_then(crate::macos_cache_volume::volume_context) {
        return error.context(context);
    }
    error
}

#[async_trait]
impl Storage for DiskCache {
    async fn get(&self, key: &str) -> Result<Cache> {
        trace!("DiskCache::get({})", key);
        let path = make_key_path(key)?;
        let lru = self.lru.clone();
        let key = key.to_owned();

        self.pool
            .spawn_blocking(move || {
                let io = match lru.lock().unwrap().get_or_init()?.get(&path) {
                    Ok(f) => f,
                    Err(LruError::FileNotInCache) => {
                        trace!("DiskCache::get({}): FileNotInCache", key);
                        return Ok(Cache::Miss);
                    }
                    Err(LruError::Io(e)) => {
                        trace!("DiskCache::get({}): IoError: {:?}", key, e);
                        return Err(e.into());
                    }
                    Err(_) => unreachable!(),
                };
                let hit = CacheRead::from(io)?;
                Ok(Cache::Hit(hit))
            })
            .await?
    }

    async fn get_with_raw(&self, key: &str) -> Result<(Cache, Option<Bytes>)> {
        match self.get_raw(key).await? {
            Some(data) => cache_hit_from_raw(data),
            None => Ok((Cache::Miss, None)),
        }
    }

    async fn get_raw(&self, key: &str) -> Result<Option<Bytes>> {
        trace!("DiskCache::get_raw({})", key);
        let path = make_key_path(key)?;
        let lru = self.lru.clone();
        let key = key.to_owned();

        self.pool
            .spawn_blocking(move || {
                // Open the entry and update recency under the lock. Reading
                // the owned file must not block other cache lookups.
                let result = {
                    let mut cache = lru.lock().unwrap();
                    cache.get_or_init()?.get(&path)
                };
                match result {
                    Ok(mut io) => {
                        let mut data = Vec::new();
                        io.read_to_end(&mut data)?;
                        trace!("DiskCache::get_raw({}): Found {} bytes", key, data.len());
                        Ok(Some(Bytes::from(data)))
                    }
                    Err(LruError::FileNotInCache) => {
                        trace!("DiskCache::get_raw({}): FileNotInCache", key);
                        Ok(None)
                    }
                    Err(LruError::Io(e)) => {
                        trace!("DiskCache::get_raw({}): IoError: {:?}", key, e);
                        Err(e.into())
                    }
                    Err(_) => unreachable!(),
                }
            })
            .await?
    }

    async fn get_path(&self, key: &str) -> GetPathResult {
        let rel_path = match make_key_path(key) {
            Ok(path) => path,
            Err(_) => return GetPathResult::Miss,
        };
        let lru = self.lru.clone();
        self.pool
            .spawn_blocking(move || {
                match lru
                    .lock()
                    .unwrap()
                    .get_or_init()
                    .ok()
                    .and_then(|c| c.get_abs_path(&rel_path))
                {
                    Some(p) => GetPathResult::Found(p),
                    None => GetPathResult::Miss,
                }
            })
            .await
            .unwrap_or(GetPathResult::Miss)
    }

    async fn put(&self, key: &str, entry: CacheWrite) -> Result<Duration> {
        trace!("DiskCache::put({})", key);
        // Delegate to put_raw after serializing the entry
        let data = entry.finish()?;
        self.put_raw(key, data.into()).await
    }

    async fn put_raw(&self, key: &str, data: Bytes) -> Result<Duration> {
        trace!("DiskCache::put_raw({}, {} bytes)", key, data.len());

        if self.rw_mode == CacheMode::ReadOnly {
            return Err(anyhow!("Cannot write to a read-only cache"));
        }

        let lru = self.lru.clone();
        let key = make_key_path(key)?;

        self.pool
            .spawn_blocking(move || {
                let result: Result<Duration> = (|| {
                    let start = Instant::now();
                    let mut f = lru
                        .lock()
                        .unwrap()
                        .get_or_init()?
                        .prepare_add(key, data.len() as u64)?;
                    f.as_file_mut().write_all(&data)?;
                    lru.lock().unwrap().get().unwrap().commit(f)?;
                    Ok(start.elapsed())
                })();
                #[cfg(target_os = "macos")]
                let result = result.map_err(|error| annotate_disk_write_error(error, &lru));
                result
            })
            .await?
    }

    async fn check(&self) -> Result<CacheMode> {
        Ok(self.rw_mode)
    }

    fn location(&self) -> String {
        format!("Local disk: {:?}", self.lru.lock().unwrap().path())
    }

    fn cache_type_name(&self) -> &'static str {
        "disk"
    }

    async fn current_size(&self) -> Result<Option<u64>> {
        Ok(self.lru.lock().unwrap().get().map(|l| l.size()))
    }
    async fn max_size(&self) -> Result<Option<u64>> {
        Ok(Some(self.lru.lock().unwrap().capacity()))
    }
    fn preprocessor_cache_mode_config(&self) -> PreprocessorCacheModeConfig {
        self.preprocessor_cache_mode_config
    }
    fn basedirs(&self) -> &[Vec<u8>] {
        &self.basedirs
    }
    async fn get_preprocessor_cache_entry(&self, key: &str) -> Result<Option<Box<dyn ReadSeek>>> {
        if !valid_cache_key(key) {
            return Ok(None);
        }
        let key = normalize_key(key);
        Ok(self
            .preprocessor_cache
            .lock()
            .unwrap()
            .get_or_init()?
            .get(key)
            .ok())
    }
    async fn put_preprocessor_cache_entry(
        &self,
        key: &str,
        preprocessor_cache_entry: PreprocessorCacheEntry,
    ) -> Result<()> {
        if self.rw_mode == CacheMode::ReadOnly {
            return Err(anyhow!("Cannot write to a read-only cache"));
        }

        if !valid_cache_key(key) {
            return Err(anyhow!("Invalid preprocessor cache key"));
        }
        let cache = self.preprocessor_cache.clone();
        let key = normalize_key(key);
        self.pool
            .spawn_blocking(move || {
                let result: Result<()> = (|| {
                    let mut f = cache.lock().unwrap().get_or_init()?.prepare_add(key, 0)?;
                    write_preprocessor_cache_entry(&preprocessor_cache_entry, f.as_file_mut())?;
                    cache.lock().unwrap().get().unwrap().commit(f)?;
                    Ok(())
                })();
                #[cfg(target_os = "macos")]
                let result = result.map_err(|error| annotate_disk_write_error(error, &cache));
                result
            })
            .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn test_macos_cache_volume_write_error_context() {
        let root = tempfile::tempdir().unwrap();
        let cache = Mutex::new(LazyDiskCache::Uninit {
            root: root.path().as_os_str().to_owned(),
            max_size: 1024,
        });
        for errno in [libc::ENOSPC, libc::EDQUOT] {
            let error = Error::new(LruError::Io(std::io::Error::from_raw_os_error(errno)));
            let error = annotate_disk_write_error(error, &cache);
            assert!(error.to_string().contains("macOS cache volume context"));
            assert!(error.chain().any(|cause| {
                cause.downcast_ref::<std::io::Error>()
                    .is_some_and(|io| io.raw_os_error() == Some(errno))
            }));
        }
        let error = Error::new(std::io::Error::from_raw_os_error(libc::EACCES));
        let error = annotate_disk_write_error(error, &cache);
        assert!(!error.to_string().contains("macOS cache volume context"));
        assert_eq!(error.downcast_ref::<std::io::Error>().unwrap().raw_os_error(),
                   Some(libc::EACCES));
    }

    #[cfg(unix)]
    #[test]
    fn test_preprocessor_cache_reports_buffered_write_errors() {
        struct FailingWriter(i32);

        impl Write for FailingWriter {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::from_raw_os_error(self.0))
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        for errno in [libc::ENOSPC, libc::EDQUOT] {
            let error = write_preprocessor_cache_entry(
                &PreprocessorCacheEntry::new(),
                FailingWriter(errno),
            )
            .unwrap_err();
            assert!(error.chain().any(|cause| {
                cause
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|io| io.raw_os_error() == Some(errno))
            }));
        }
    }

    #[test]
    fn test_preprocessor_cache_entry_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let cache = DiskCache::new(
            dir.path(),
            1024 * 1024,
            runtime.handle(),
            PreprocessorCacheModeConfig::default(),
            CacheMode::ReadWrite,
            vec![],
        );
        let entry = PreprocessorCacheEntry::new();
        runtime.block_on(async {
            cache
                .put_preprocessor_cache_entry("abcdef", entry.clone())
                .await
                .unwrap();
            let mut file = cache
                .get_preprocessor_cache_entry("abcdef")
                .await
                .unwrap()
                .unwrap();
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).unwrap();
            assert!(!bytes.is_empty());
            assert_eq!(PreprocessorCacheEntry::read(&bytes).unwrap(), entry);
        });
    }

    #[test]
    fn test_disk_cache_key_paths() {
        assert_eq!(
            make_key_path("012345abcdef").unwrap(),
            Path::new("0").join("1").join("012345abcdef")
        );
        for invalid in ["", "0", "01", "../escape", "ab/escape", "éabc", "ABC", "abC"] {
            assert!(make_key_path(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn test_invalid_cache_keys_are_rejected_without_io() {
        let tempdir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let disk = DiskCache::new(
            tempdir.path(),
            1024 * 1024,
            runtime.handle(),
            PreprocessorCacheModeConfig::default(),
            CacheMode::ReadWrite,
            vec![],
        );
        runtime.block_on(async {
            assert!(disk.get("../escape").await.is_err());
            assert!(disk.get_raw("x").await.is_err());
            assert!(matches!(disk.get_path("éabc").await, GetPathResult::Miss));
            assert!(disk.put_raw("../escape", Bytes::new()).await.is_err());
            assert!(disk.get_preprocessor_cache_entry("ab").await.unwrap().is_none());
            assert!(disk.get("abC").await.is_err());
            assert!(disk.get_raw("ABC").await.is_err());
            assert!(matches!(disk.get_path("aBc").await, GetPathResult::Miss));
            assert!(disk.put_raw("abC", Bytes::new()).await.is_err());
            assert!(disk.get_preprocessor_cache_entry("Abc").await.unwrap().is_none());
        });
    }

    #[test]
    fn test_disk_cache_get_with_raw() {
        let tempdir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let disk = DiskCache::new(
            tempdir.path(),
            1024 * 1024,
            runtime.handle(),
            PreprocessorCacheModeConfig::default(),
            CacheMode::ReadWrite,
            vec![],
        );

        runtime.block_on(async {
            let key = "012345abcdef";
            let (miss, raw) = disk.get_with_raw(key).await.unwrap();
            assert!(matches!(miss, Cache::Miss));
            assert!(raw.is_none());

            let mut entry = CacheWrite::new();
            entry.put_stdout(b"local compiler output").unwrap();
            let data = Bytes::from(entry.finish().unwrap());
            disk.put_raw(key, data.clone()).await.unwrap();

            let (hit, raw) = disk.get_with_raw(key).await.unwrap();
            let Cache::Hit(mut reader) = hit else {
                panic!("Expected a parsed local cache hit");
            };
            assert_eq!(raw.unwrap(), data);
            assert_eq!(reader.get_stdout(), b"local compiler output");
        });
    }

    #[test]
    fn test_disk_cache_type_name() {
        let tempdir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();

        let disk = DiskCache::new(
            tempdir.path(),
            1024 * 1024,
            runtime.handle(),
            PreprocessorCacheModeConfig::default(),
            CacheMode::ReadWrite,
            vec![],
        );

        assert_eq!(disk.cache_type_name(), "disk");
    }
}
