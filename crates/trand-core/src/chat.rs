//! A single authenticated peer, with one bidirectional QUIC stream per item.
//! The caller owns all visible history. No transcript is written by the protocol.
use std::{net::IpAddr, path::Path, time::Duration};

use anyhow::{Context, Result, ensure};
use iroh::{
    Endpoint,
    endpoint::{Connection, RecvStream, SendStream},
};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncWriteExt},
    time::{Instant, timeout, timeout_at},
};

use crate::{
    ConnectionFailure, IDLE, Protocol, READY, Route, TICKET_LIFETIME, Ticket, authenticate, bind,
    endpoint, route, transfer,
};

pub const MAX_TEXT: usize = 64 * 1024;
const MAX_NAME: usize = 1024;
const TEXT: u8 = 1;
const FILE: u8 = 2;
const DECLINE: u8 = 0;
const OFFER_TTL: Duration = Duration::from_secs(300);

pub struct Conversation {
    pub(crate) endpoint: Endpoint,
    pub(crate) conn: Connection,
}

pub enum Incoming {
    Text(String),
    File(Box<Offer>),
}

/// Display-only metadata. The local application must choose a fresh destination.
pub struct Offer {
    name: String,
    bytes: u64,
    deadline: Instant,
    send: SendStream,
    recv: RecvStream,
}

fn validate_text(text: &str) -> Result<()> {
    ensure!(
        text.len() <= MAX_TEXT && !text.trim().is_empty(),
        "invalid text length"
    );
    Ok(())
}

pub(crate) fn validate_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= MAX_NAME
            && name != "."
            && name != ".."
            && !name.contains(['/', '\\', ':'])
            && !name.chars().any(|c| c.is_control()
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')),
        "invalid file name"
    );
    Ok(())
}

impl Conversation {
    /// Advertise a one-use invitation. The inviter must be reachable over LAN UDP.
    pub async fn host(ip: Option<IpAddr>, ready: impl FnOnce(&str) -> Result<()>) -> Result<Self> {
        let endpoint = bind(ip, Some(Protocol::Chat)).await?;
        let ticket = Ticket::new(endpoint.id(), endpoint::addresses(&endpoint, ip)?)?;
        let deadline = Instant::now() + TICKET_LIFETIME;
        ready(&ticket.encode(Protocol::Chat)?)?;
        let mut session = timeout_at(deadline, authenticate(&endpoint, ticket.token))
            .await
            .context(ConnectionFailure::Expired)??;
        timeout(IDLE, session.send.write_all(&[READY])).await??;
        session.send.finish()?;
        Ok(Self {
            endpoint,
            conn: session.conn,
        })
    }

    pub async fn join(ticket: &str, ip: Option<IpAddr>) -> Result<Self> {
        let (addr, token) =
            Ticket::decode(ticket, Protocol::Chat).context("invalid chat ticket")?;
        let endpoint = bind(ip, None).await?;
        let conn = timeout(IDLE, endpoint.connect(addr, Protocol::Chat.alpn()))
            .await
            .context(ConnectionFailure::Timeout)?
            .context(ConnectionFailure::Unreachable)?;
        timeout(IDLE, async {
            let (mut send, mut recv) = conn.open_bi().await?;
            send.write_all(&token).await?;
            send.finish()?;
            ensure!(recv.read_to_end(1).await? == [READY], "invitation rejected");
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("authorization timed out")??;
        Ok(Self { endpoint, conn })
    }

    pub fn route(&self) -> Route {
        route(&self.conn)
    }

    /// Completes when the peer has decoded this message, not when a person reads it.
    pub async fn send_text(&self, text: &str) -> Result<()> {
        validate_text(text)?;
        timeout(IDLE, async {
            let (mut send, mut recv) = self.conn.open_bi().await?;
            send.write_all(&[TEXT]).await?;
            send.write_all(text.as_bytes()).await?;
            send.finish()?;
            ensure!(
                recv.read_to_end(1).await? == [READY],
                "missing text receipt"
            );
            Ok(())
        })
        .await
        .context("text receipt timeout")?
    }

    /// Run a single receive loop. Offers can be answered separately without blocking text.
    pub async fn next(&self) -> Result<Incoming> {
        let (mut send, mut recv) = self.conn.accept_bi().await?;
        timeout(IDLE, async {
            match recv.read_u8().await? {
                TEXT => {
                    let text = String::from_utf8(recv.read_to_end(MAX_TEXT).await?)
                        .map_err(|_| anyhow::anyhow!("invalid UTF-8"))?;
                    validate_text(&text)?;
                    send.write_all(&[READY]).await?;
                    send.finish()?;
                    Ok(Incoming::Text(text))
                }
                FILE => {
                    let bytes = recv.read_u64().await?;
                    let len = recv.read_u16().await? as usize;
                    ensure!(len <= MAX_NAME, "file name too long");
                    let mut buf = vec![0; len];
                    recv.read_exact(&mut buf).await?;
                    let name =
                        String::from_utf8(buf).map_err(|_| anyhow::anyhow!("invalid name"))?;
                    validate_name(&name)?;
                    Ok(Incoming::File(Box::new(Offer {
                        name,
                        bytes,
                        send,
                        recv,
                        deadline: Instant::now() + OFFER_TTL,
                    })))
                }
                _ => anyhow::bail!("unsupported item"),
            }
        })
        .await
        .context("incomplete item")?
    }

    /// None means the peer explicitly declined. Only upload after consent.
    pub async fn send_file(
        &self,
        path: &Path,
        progress: impl FnMut(u64, u64),
    ) -> Result<Option<blake3::Hash>> {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .context("invalid name")?;
        validate_name(name)?;
        let file = File::open(path).await?;
        let meta = file.metadata().await?;
        ensure!(meta.is_file(), "not a regular file");
        let (mut send, mut recv) = timeout(IDLE, async {
            let (mut send, recv) = self.conn.open_bi().await?;
            send.write_all(&[FILE]).await?;
            send.write_u64(meta.len()).await?;
            send.write_u16(name.len() as u16).await?;
            send.write_all(name.as_bytes()).await?;
            Ok::<_, anyhow::Error>((send, recv))
        })
        .await??;
        match timeout(OFFER_TTL, recv.read_u8())
            .await
            .context("offer expired")??
        {
            DECLINE => return Ok(None),
            READY => (),
            _ => anyhow::bail!("invalid offer response"),
        }
        let payload = transfer::upload(file, meta.len(), &mut send, progress).await?;
        send.finish()?;
        let ack = timeout(IDLE, recv.read_to_end(32)).await??;
        ensure!(
            ack == payload.digest.as_bytes(),
            "invalid save confirmation"
        );
        Ok(Some(payload.digest))
    }

    pub async fn close(&self) {
        self.conn.close(0u32.into(), b"end");
        self.endpoint.close().await;
    }
}

impl Drop for Conversation {
    fn drop(&mut self) {
        self.conn.close(0u32.into(), b"end");
    }
}

impl Offer {
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
    pub fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }

    pub async fn decline(mut self) -> Result<()> {
        timeout(IDLE, self.send.write_all(&[DECLINE])).await??;
        self.send.finish()?;
        Ok(())
    }

    pub async fn accept(
        self,
        destination: &Path,
        progress: impl FnMut(u64, u64),
    ) -> Result<blake3::Hash> {
        self.accept_with_save(destination, progress, async { Ok(()) })
            .await
    }

    /// For document providers, confirm only after copying the verified staging
    /// file to the user-selected document. The caller owns staging cleanup.
    pub async fn accept_with_save(
        mut self,
        destination: &Path,
        progress: impl FnMut(u64, u64),
        save: impl Future<Output = Result<()>>,
    ) -> Result<blake3::Hash> {
        ensure!(!self.expired(), "offer expired");
        ensure!(!destination.try_exists()?, "destination already exists");
        timeout(IDLE, self.send.write_all(&[READY])).await??;
        let payload =
            transfer::download_expected(&mut self.recv, destination, Some(self.bytes), progress)
                .await?;
        timeout(IDLE, save).await??;
        timeout(IDLE, self.send.write_all(payload.digest.as_bytes())).await??;
        self.send.finish()?;
        Ok(payload.digest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    const LOCAL: Option<IpAddr> = Some(IpAddr::V4(Ipv4Addr::LOCALHOST));

    async fn pair() -> Result<(Conversation, Conversation)> {
        let (tx, rx) = tokio::sync::oneshot::channel::<String>();
        tokio::try_join!(
            Conversation::host(LOCAL, |t| {
                tx.send(t.to_owned()).unwrap();
                Ok(())
            }),
            async {
                let t = rx.await?;
                assert!(Ticket::decode(&t, Protocol::Pull).is_err());
                assert!(Ticket::decode(&t, Protocol::Push).is_err());
                let (addr, _) = Ticket::decode(&t, Protocol::Chat)?;
                let forged = Ticket::new(addr.id, addr.ip_addrs().copied().collect())?
                    .encode(Protocol::Chat)?;
                assert!(Conversation::join(&forged, LOCAL).await.is_err());
                Conversation::join(&t, LOCAL).await
            }
        )
    }

    #[tokio::test]
    async fn duplex_limits_and_close() -> Result<()> {
        let (a, b) = pair().await?;
        for bad in ["", " \n", &"x".repeat(MAX_TEXT + 1)] {
            assert!(a.send_text(bad).await.is_err());
        }
        let s = "🦀".repeat(MAX_TEXT / 4);
        let code = "你好\n    fn main() {}\n";
        let (_, _, left, right) =
            tokio::try_join!(a.send_text(&s), b.send_text(code), a.next(), b.next())?;
        assert!(matches!(left,Incoming::Text(t) if t==code));
        assert!(matches!(right,Incoming::Text(t) if t==s));
        a.close().await;
        assert!(timeout(Duration::from_secs(5), b.next()).await?.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn offers_do_not_block_chat_or_overwrite_files() -> Result<()> {
        let (a, b) = pair().await?;
        let dir = tempfile::tempdir()?;
        let src = dir.path().join("示例.txt");
        let dest = dir.path().join("copy");
        std::fs::write(&src, b"abc")?;
        let (result, ()) = tokio::try_join!(a.send_file(&src, |_, _| {}), async {
            let Incoming::File(f) = b.next().await? else {
                panic!()
            };
            assert_eq!(f.name(), "示例.txt");
            assert_eq!(f.bytes(), 3);
            let (_, item) = tokio::try_join!(b.send_text("收到"), a.next())?;
            assert!(matches!(item, Incoming::Text(_)));
            f.decline().await
        })?;
        assert!(result.is_none());
        let (sent, saved) = tokio::try_join!(a.send_file(&src, |_, _| {}), async {
            let Incoming::File(f) = b.next().await? else {
                panic!()
            };
            f.accept(&dest, |_, _| {}).await
        })?;
        assert_eq!(Some(saved), sent);
        std::fs::write(&src, b"xyz")?;
        let (s, r) = tokio::join!(a.send_file(&src, |_, _| {}), async {
            let Incoming::File(f) = b.next().await.unwrap() else {
                panic!()
            };
            f.accept(&dest, |_, _| {}).await
        });
        assert!(s.is_err() && r.is_err());
        a.close().await;
        assert_eq!(std::fs::read(&dest)?, b"abc");
        Ok(())
    }

    #[test]
    fn reject_unsafe_file_names() {
        for name in [
            ".",
            "..",
            "../abc",
            "a\\b",
            "x:stream",
            "a\0",
            "abc\u{202e}txt",
        ] {
            assert!(validate_name(name).is_err());
        }
    }

    #[tokio::test]
    async fn failed_document_save_never_confirms_staging_as_delivery() -> Result<()> {
        let (a, b) = pair().await?;
        let dir = tempfile::tempdir()?;
        let src = dir.path().join("source");
        let staged = dir.path().join("verified");
        std::fs::write(&src, b"sample")?;
        let (sent, saved) = tokio::join!(a.send_file(&src, |_, _| {}), async {
            let Incoming::File(f) = b.next().await.unwrap() else {
                panic!()
            };
            f.accept_with_save(&staged, |_, _| {}, async {
                assert_eq!(std::fs::read(&staged)?, b"sample");
                anyhow::bail!("document provider failed")
            })
            .await
        });
        assert!(sent.is_err() && saved.is_err());
        let (_, message) = tokio::try_join!(b.send_text("retry"), a.next())?;
        assert!(matches!(message, Incoming::Text(t) if t == "retry"));
        Ok(())
    }
}
