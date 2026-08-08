//! Disk TTL cache for HTTP responses (JSON) and downloaded PDFs.
//!
//! Keyed by the normalized full request URL (params sorted upstream). An entry
//! stores the body bytes, the content type, and a store timestamp. Reads and
//! writes are best-effort: a cache fault is a non-blocking warning, and the
//! operation still succeeds (FR-021). Corrupt or expired entries are ignored
//! and refreshed (FR-022). Callers pass `no_cache` to bypass entirely (FR-020).

use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// A cached HTTP response body plus metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheEntry {
    /// Seconds since the Unix epoch when this entry was stored.
    pub stored_at: u64,
    /// The response `Content-Type`, if known.
    pub content_type: Option<String>,
    /// The response body bytes.
    #[serde(with = "base64_bytes")]
    pub body: Vec<u8>,
}

/// Best-effort on-disk cache. Cloneable; all state is the directory + TTL.
#[derive(Debug, Clone)]
pub struct DiskCache {
    dir: PathBuf,
    ttl: Duration,
}

impl DiskCache {
    /// Create a cache rooted at `dir` with the given `ttl`.
    #[must_use]
    pub fn new(dir: PathBuf, ttl: Duration) -> Self {
        Self { dir, ttl }
    }

    /// Path of the cache file for a normalized URL key.
    fn path_for(&self, key: &str) -> PathBuf {
        let mut hasher = Sha256::new();
        hasher.update(key.as_bytes());
        let digest = hasher.finalize();
        let mut hex = String::with_capacity(digest.len() * 2);
        for b in digest {
            use std::fmt::Write as _;
            let _ = write!(hex, "{b:02x}");
        }
        self.dir.join(format!("{hex}.json"))
    }

    /// Read a fresh (non-expired, non-corrupt) entry for `key`, if any.
    ///
    /// A read fault or a stale/corrupt entry yields `None` (non-blocking); the
    /// caller then performs a fresh request.
    #[tracing::instrument(skip(self), fields(cache.op = "read"))]
    pub fn get(&self, key: &str) -> Option<CacheEntry> {
        let path = self.path_for(key);
        let raw = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                tracing::debug!("cache miss");
                return None;
            }
            Err(e) => {
                tracing::warn!(error = %e, "cache read failed; ignoring");
                return None;
            }
        };
        let entry: CacheEntry = match serde_json::from_slice(&raw) {
            Ok(entry) => entry,
            Err(e) => {
                tracing::warn!(error = %e, "corrupt cache entry; ignoring");
                return None;
            }
        };
        if self.is_expired(&entry) {
            tracing::debug!("stale cache entry; ignoring");
            return None;
        }
        tracing::debug!("cache hit");
        Some(entry)
    }

    /// Store an entry for `key`. Failures are non-blocking warnings.
    #[tracing::instrument(skip(self, body), fields(cache.op = "write", bytes = body.len()))]
    pub fn put(&self, key: &str, content_type: Option<String>, body: &[u8]) {
        let entry = CacheEntry {
            stored_at: now_secs(),
            content_type,
            body: body.to_vec(),
        };
        if let Err(e) = self.write_entry(key, &entry) {
            tracing::warn!(error = %e, "cache write failed; continuing");
        } else {
            tracing::debug!("cache write");
        }
    }

    fn write_entry(&self, key: &str, entry: &CacheEntry) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let path = self.path_for(key);
        let serialized = serde_json::to_vec(entry)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        // Temp-then-rename so a concurrent reader never sees a half-written file.
        let tmp = tmp_path(&path);
        std::fs::write(&tmp, &serialized)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    fn is_expired(&self, entry: &CacheEntry) -> bool {
        let age = now_secs().saturating_sub(entry.stored_at);
        age > self.ttl.as_secs()
    }
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_owned();
    os.push(format!(".{}.tmp", std::process::id()));
    PathBuf::from(os)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Serde helper storing raw bytes as a base64 string in JSON.
mod base64_bytes {
    use serde::{Deserialize, Deserializer, Serializer};

    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(d)?;
        decode(&text).map_err(serde::de::Error::custom)
    }

    fn encode(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let b0 = u32::from(chunk[0]);
            let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
            let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
            let n = (b0 << 16) | (b1 << 8) | b2;
            out.push(ALPHABET[(n >> 18 & 63) as usize] as char);
            out.push(ALPHABET[(n >> 12 & 63) as usize] as char);
            out.push(if chunk.len() > 1 {
                ALPHABET[(n >> 6 & 63) as usize] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                ALPHABET[(n & 63) as usize] as char
            } else {
                '='
            });
        }
        out
    }

    fn decode(text: &str) -> Result<Vec<u8>, String> {
        fn val(c: u8) -> Result<u32, String> {
            match c {
                b'A'..=b'Z' => Ok(u32::from(c - b'A')),
                b'a'..=b'z' => Ok(u32::from(c - b'a') + 26),
                b'0'..=b'9' => Ok(u32::from(c - b'0') + 52),
                b'+' => Ok(62),
                b'/' => Ok(63),
                _ => Err("invalid base64 character".to_string()),
            }
        }
        let cleaned: Vec<u8> = text.bytes().filter(|&b| b != b'=').collect();
        let mut out = Vec::with_capacity(cleaned.len() / 4 * 3);
        for chunk in cleaned.chunks(4) {
            let mut n = 0u32;
            for (i, &c) in chunk.iter().enumerate() {
                n |= val(c)? << (18 - 6 * i);
            }
            out.push((n >> 16 & 0xFF) as u8);
            if chunk.len() > 2 {
                out.push((n >> 8 & 0xFF) as u8);
            }
            if chunk.len() > 3 {
                out.push((n & 0xFF) as u8);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_cache(ttl: Duration) -> (tempfile::TempDir, DiskCache) {
        let dir = tempfile::tempdir().expect("tempdir");
        let cache = DiskCache::new(dir.path().to_path_buf(), ttl);
        (dir, cache)
    }

    #[test]
    fn put_then_get_roundtrips() {
        let (_dir, cache) = tmp_cache(Duration::from_secs(3600));
        cache.put("k", Some("application/json".to_string()), b"hello");
        let entry = cache.get("k").expect("hit");
        assert_eq!(entry.body, b"hello");
        assert_eq!(entry.content_type.as_deref(), Some("application/json"));
    }

    #[test]
    fn miss_returns_none() {
        let (_dir, cache) = tmp_cache(Duration::from_secs(3600));
        assert!(cache.get("absent").is_none());
    }

    #[test]
    fn expired_entry_is_ignored() {
        let (_dir, cache) = tmp_cache(Duration::from_secs(0));
        cache.put("k", None, b"data");
        std::thread::sleep(Duration::from_millis(1100));
        assert!(cache.get("k").is_none());
    }

    #[test]
    fn corrupt_entry_is_ignored() {
        let (dir, cache) = tmp_cache(Duration::from_secs(3600));
        cache.put("k", None, b"data");
        // Corrupt the file on disk.
        let path = cache.path_for("k");
        std::fs::write(&path, b"not json").expect("write");
        assert!(cache.get("k").is_none());
        let _ = dir;
    }

    #[test]
    fn binary_pdf_bytes_roundtrip() {
        let (_dir, cache) = tmp_cache(Duration::from_secs(3600));
        let body = b"%PDF-1.4\x00\x01\x02\xff\xfe";
        cache.put("pdf", Some("application/pdf".to_string()), body);
        let entry = cache.get("pdf").expect("hit");
        assert_eq!(entry.body, body);
    }
}
