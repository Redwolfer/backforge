//! Collects a streamed body: a capped in-memory preview, and past the cap
//! the whole body in a temp file.

use std::path::{Path, PathBuf};

use tokio::io::{AsyncWriteExt, BufWriter};

use crate::Error;

const SPILL_BUFFER: usize = 64 * 1024;

pub(crate) struct BodySink {
    limit: usize,
    dir: PathBuf,
    preview: Vec<u8>,
    spill: Option<Spill>,
    total: u64,
}

impl BodySink {
    /// `expected` is the announced length, used to size the preview once.
    pub fn new(limit: usize, dir: &Path, expected: Option<u64>) -> Self {
        let initial = expected
            .map_or(16 * 1024, |n| usize::try_from(n).unwrap_or(usize::MAX))
            .min(limit);
        Self {
            limit,
            dir: dir.to_owned(),
            preview: Vec::with_capacity(initial),
            spill: None,
            total: 0,
        }
    }

    pub fn total(&self) -> u64 {
        self.total
    }

    pub async fn push(&mut self, chunk: &[u8]) -> Result<(), Error> {
        self.total += chunk.len() as u64;
        let room = self.limit - self.preview.len();
        let (head, rest) = chunk.split_at(chunk.len().min(room));
        if !head.is_empty() {
            self.grow_preview(head.len());
            self.preview.extend_from_slice(head);
        }
        if rest.is_empty() {
            return Ok(());
        }
        if self.spill.is_none() {
            let mut spill = Spill::create(&self.dir).await?;
            spill.write(&self.preview).await?;
            self.spill = Some(spill);
        }
        if let Some(spill) = &mut self.spill {
            spill.write(rest).await?;
        }
        Ok(())
    }

    /// Doubles like `Vec`, but never past the limit, so a full preview
    /// costs `limit` bytes and not the next power of two.
    fn grow_preview(&mut self, extra: usize) {
        let need = self.preview.len() + extra;
        if need > self.preview.capacity() {
            let target = (self.preview.capacity() * 2).max(need).min(self.limit);
            self.preview.reserve_exact(target - self.preview.len());
        }
    }

    /// Returns the preview, the spill file (kept), and the total size.
    pub async fn finish(mut self) -> Result<(Vec<u8>, Option<PathBuf>, u64), Error> {
        let path = match self.spill.take() {
            Some(spill) => Some(spill.keep().await?),
            None => None,
        };
        Ok((std::mem::take(&mut self.preview), path, self.total))
    }
}

/// A temp file that deletes itself unless kept, so a cancelled or failed
/// download leaves nothing behind.
struct Spill {
    path: PathBuf,
    file: Option<BufWriter<tokio::fs::File>>,
}

impl Spill {
    async fn create(dir: &Path) -> Result<Self, Error> {
        let err = |path: &Path, source| Error::Spill {
            path: path.to_owned(),
            source,
        };
        tokio::fs::create_dir_all(dir)
            .await
            .map_err(|e| err(dir, e))?;
        let path = dir.join(format!(
            "{}{}{}",
            crate::SPILL_PREFIX,
            bf_core::Id::new(),
            crate::SPILL_SUFFIX
        ));
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .await
            .map_err(|e| err(&path, e))?;
        // tokio copies each write into its own buffer (2 MiB by default);
        // keep that at our buffer size so spilling costs ~128 KiB.
        file.set_max_buf_size(SPILL_BUFFER);
        Ok(Self {
            file: Some(BufWriter::with_capacity(SPILL_BUFFER, file)),
            path,
        })
    }

    async fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if let Some(f) = &mut self.file {
            f.write_all(bytes).await.map_err(|source| Error::Spill {
                path: self.path.clone(),
                source,
            })?;
        }
        Ok(())
    }

    async fn keep(mut self) -> Result<PathBuf, Error> {
        if let Some(mut f) = self.file.take() {
            let flushed = f.flush().await;
            let mut inner = f.into_inner();
            let synced = match flushed {
                Ok(()) => inner.flush().await,
                Err(e) => Err(e),
            };
            drop(inner);
            if let Err(source) = synced {
                // `self` still deletes the file on drop.
                return Err(Error::Spill {
                    path: self.path.clone(),
                    source,
                });
            }
        }
        Ok(std::mem::take(&mut self.path))
    }
}

impl Drop for Spill {
    fn drop(&mut self) {
        // Close the handle first; std opens files with delete sharing, so
        // the removal also works while a background write still holds it.
        drop(self.file.take());
        if !self.path.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        std::env::temp_dir().join(format!("bf-http-sink-{}", bf_core::Id::new()))
    }

    #[tokio::test]
    async fn small_body_stays_in_memory() {
        let dir = temp_dir();
        let mut s = BodySink::new(10, &dir, None);
        s.push(b"hello").await.unwrap();
        let (preview, file, total) = s.finish().await.unwrap();
        assert_eq!(preview, b"hello");
        assert!(file.is_none());
        assert_eq!(total, 5);
        assert!(!dir.exists());
    }

    #[tokio::test]
    async fn large_body_spills_whole_body() {
        let dir = temp_dir();
        let mut s = BodySink::new(4, &dir, Some(100));
        s.push(b"abc").await.unwrap();
        s.push(b"defgh").await.unwrap();
        s.push(b"ij").await.unwrap();
        let (preview, file, total) = s.finish().await.unwrap();
        assert_eq!(preview, b"abcd");
        assert_eq!(preview.capacity(), 4);
        assert_eq!(total, 10);
        let file = file.unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"abcdefghij");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn dropped_sink_deletes_spill() {
        let dir = temp_dir();
        let mut s = BodySink::new(2, &dir, None);
        s.push(b"abcdef").await.unwrap();
        drop(s);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
