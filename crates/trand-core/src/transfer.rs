use std::{
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use tokio::{
    fs::File,
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    time::timeout,
};

use crate::endpoint::IDLE;

const BLOCK: usize = 256 * 1024;

pub(crate) struct Payload {
    pub bytes: u64,
    pub elapsed: Duration,
    pub digest: blake3::Hash,
    pub save: Duration,
}

// Both directions use the same bounded copy loop. Each block has its own idle deadline.
async fn copy_payload(
    input: &mut (impl AsyncRead + Unpin),
    output: &mut (impl AsyncWrite + Unpin),
    bytes: u64,
    mut progress: impl FnMut(u64, u64),
) -> Result<Payload> {
    let mut buf = vec![0; BLOCK];
    let mut hasher = blake3::Hasher::new();
    let mut done = 0;
    let start = Instant::now();
    while done < bytes {
        let n = (bytes - done).min(BLOCK as u64) as usize;
        timeout(IDLE, input.read_exact(&mut buf[..n]))
            .await
            .context("data read timed out")?
            .context("truncated file or read error")?;
        hasher.update(&buf[..n]);
        timeout(IDLE, output.write_all(&buf[..n]))
            .await
            .context("data write timed out")?
            .context("cannot write file data")?;
        done += n as u64;
        progress(done, bytes);
    }
    timeout(IDLE, output.flush())
        .await
        .context("flush timed out")??;
    Ok(Payload {
        bytes,
        elapsed: start.elapsed(),
        digest: hasher.finalize(),
        save: Duration::ZERO,
    })
}

async fn require_end(input: &mut (impl AsyncRead + Unpin)) -> Result<()> {
    let n = timeout(IDLE, input.read(&mut [0]))
        .await
        .context("missing end of stream")??;
    ensure!(n == 0, "unexpected bytes after declared length");
    Ok(())
}

// Wire order: u64 big-endian length, exact file bytes, 32-byte BLAKE3, FIN.
// No peer-supplied file name ever participates in local path resolution.
pub(crate) async fn upload(
    mut source: File,
    bytes: u64,
    stream: &mut (impl AsyncWrite + Unpin),
    progress: impl FnMut(u64, u64),
) -> Result<Payload> {
    timeout(IDLE, stream.write_u64(bytes))
        .await
        .context("sending size timed out")??;
    let payload = copy_payload(&mut source, stream, bytes, progress).await?;
    require_end(&mut source)
        .await
        .context("source size changed")?;
    timeout(IDLE, stream.write_all(payload.digest.as_bytes()))
        .await
        .context("sending hash timed out")??;
    Ok(payload)
}

pub(crate) async fn download(
    stream: &mut (impl AsyncRead + Unpin),
    destination: &Path,
    progress: impl FnMut(u64, u64),
) -> Result<Payload> {
    download_expected(stream, destination, None, progress).await
}

pub(crate) async fn download_expected(
    stream: &mut (impl AsyncRead + Unpin),
    destination: &Path,
    expected: Option<u64>,
    progress: impl FnMut(u64, u64),
) -> Result<Payload> {
    let bytes = timeout(IDLE, stream.read_u64())
        .await
        .context("waiting for file size timed out")?
        .context("sender rejected ticket or closed")?;
    ensure!(
        expected.is_none_or(|size| size == bytes),
        "file size changed"
    );
    let dir = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let (file, temp_path) = tempfile::Builder::new()
        .prefix(".trand-")
        .suffix(".part")
        .tempfile_in(dir)
        .context("cannot create temporary output")?
        .into_parts();
    let mut output = File::from_std(file);
    let mut payload = copy_payload(stream, &mut output, bytes, progress).await?;
    let mut digest = [0; 32];
    timeout(IDLE, stream.read_exact(&mut digest))
        .await
        .context("waiting for hash timed out")??;
    require_end(stream).await?;
    ensure!(payload.digest == digest, "BLAKE3 mismatch");
    let start = Instant::now();
    timeout(IDLE, output.sync_all())
        .await
        .context("file sync timed out")??;
    drop(output);
    temp_path
        .persist_noclobber(destination)
        .context("cannot save file without overwriting")?;
    payload.save = start.elapsed();
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(data: &[u8]) -> Vec<u8> {
        let mut frame = (data.len() as u64).to_be_bytes().to_vec();
        frame.extend_from_slice(data);
        frame.extend_from_slice(blake3::hash(data).as_bytes());
        frame
    }

    #[tokio::test]
    async fn invalid_payloads_never_commit() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("out");
        let good = frame(b"hello");
        let mut corrupt = good.clone();
        corrupt[8] ^= 1;
        let mut extra = good.clone();
        extra.push(1);
        for mut input in [&good[..9], &good[..good.len() - 1], &corrupt, &extra] {
            assert!(download(&mut input, &dest, |_, _| {}).await.is_err());
            assert_eq!(dir.path().read_dir().unwrap().count(), 0);
        }
    }

    #[tokio::test]
    async fn zero_and_multiblock_files_and_concurrent_destination() {
        let dir = tempfile::tempdir().unwrap();
        for size in [0, BLOCK * 2 + 7] {
            let dest = dir.path().join(size.to_string());
            let data = vec![123; size];
            let wire = frame(&data);
            let mut done = 0;
            let result = download(&mut wire.as_slice(), &dest, |n, total| {
                assert!(n > done && n - done <= BLOCK as u64 && n <= total);
                done = n;
            })
            .await
            .unwrap();
            assert_eq!(done, size as u64);
            assert_eq!(result.digest, blake3::hash(&data));
            assert_eq!(std::fs::read(&dest).unwrap(), data);
            assert!(
                download(&mut frame(b"other").as_slice(), &dest, |_, _| {})
                    .await
                    .is_err()
            );
            assert_eq!(std::fs::read(&dest).unwrap(), data);
        }
    }
}
