//! Ticket-authenticated LAN file transfers and temporary conversations.
pub mod batch;
pub mod chat;
mod endpoint;
pub mod nearby;
#[cfg(test)]
mod tests;
mod ticket;
mod transfer;

use std::{
    net::IpAddr,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use iroh::{
    Endpoint,
    endpoint::{Connection, RecvStream, SendStream},
};
use tokio::{fs::File, time::timeout};

pub use endpoint::Route;
use endpoint::{IDLE, bind, route};
use ticket::{Protocol, Ticket};
use transfer::Payload;

#[derive(Debug)]
pub struct Report {
    pub route: Route,
    pub bind: Duration,
    pub handshake: Duration,
    pub bytes: u64,
    pub data: Duration,
    pub save: Duration,
    pub confirm: Duration,
    pub shutdown: Duration,
    pub blake3: blake3::Hash,
}

impl Report {
    fn new(
        route: Route,
        bind: Duration,
        handshake: Duration,
        payload: Payload,
        confirm: Duration,
    ) -> Self {
        Self {
            route,
            bind,
            handshake,
            bytes: payload.bytes,
            data: payload.elapsed,
            save: payload.save,
            confirm,
            shutdown: Duration::ZERO,
            blake3: payload.digest,
        }
    }

    pub fn mib_per_second(&self) -> f64 {
        self.bytes as f64 / 1_048_576.0 / self.data.as_secs_f64().max(f64::EPSILON)
    }
}

struct Session {
    conn: Connection,
    send: SendStream,
    recv: RecvStream,
    handshake: Duration,
}

// An invalid or stalled peer must not consume the one valid transfer.
async fn authenticate(endpoint: &Endpoint, token: [u8; 32]) -> Result<Session> {
    loop {
        let incoming = endpoint.accept().await.context("listener closed")?;
        let attempt = async {
            let start = Instant::now();
            let conn = incoming.await?;
            let handshake = start.elapsed();
            let (send, mut recv) = conn.accept_bi().await?;
            let mut presented = [0; 32];
            recv.read_exact(&mut presented).await?;
            // Hash equality uses a constant-time comparison for the 32-byte secret.
            if blake3::Hash::from_bytes(token) != presented {
                conn.close(1u32.into(), b"invalid token");
                anyhow::bail!("invalid token");
            }
            Ok::<_, anyhow::Error>(Session {
                conn,
                send,
                recv,
                handshake,
            })
        };
        if let Ok(Ok(session)) = timeout(Duration::from_secs(10), attempt).await {
            return Ok(session);
        }
    }
}

const TICKET_LIFETIME: Duration = Duration::from_secs(300);
const READY: u8 = 1;

/// Context for failures before a peer session has been established.
#[derive(Debug)]
pub enum ConnectionFailure {
    Expired,
    Timeout,
    Unreachable,
}

impl std::fmt::Display for ConnectionFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Expired => "ticket expired waiting for an authorized peer",
            Self::Timeout => "handshake timed out",
            Self::Unreachable => "cannot connect to peer",
        })
    }
}

enum Transfer<'a> {
    Upload(File, u64),
    Download(&'a Path),
}

impl<'a> Transfer<'a> {
    async fn source(path: &Path) -> Result<Self> {
        let file = File::open(path).await.context("cannot open input")?;
        let meta = file.metadata().await?;
        ensure!(meta.is_file(), "input must be a regular file");
        Ok(Self::Upload(file, meta.len()))
    }

    fn destination(path: &'a Path) -> Result<Self> {
        ensure!(!path.try_exists()?, "destination already exists");
        if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            ensure!(dir.is_dir(), "destination directory does not exist");
        }
        Ok(Self::Download(path))
    }

    async fn listen(
        self,
        ip: Option<IpAddr>,
        ready: impl FnOnce(&str) -> Result<()>,
        progress: impl FnMut(u64, u64),
    ) -> Result<Report> {
        let protocol = match self {
            Self::Upload(..) => Protocol::Pull,
            Self::Download(_) => Protocol::Push,
        };
        let start = Instant::now();
        let endpoint = bind(ip, Some(protocol)).await?;
        let binding = start.elapsed();
        let result = async {
            let ticket = Ticket::new(endpoint.id(), endpoint::addresses(&endpoint, ip)?)?;
            let deadline = tokio::time::Instant::now() + TICKET_LIFETIME;
            ready(&ticket.encode(protocol)?)?;
            let mut session =
                tokio::time::timeout_at(deadline, authenticate(&endpoint, ticket.token))
                    .await
                    .context(ConnectionFailure::Expired)??;
            if protocol == Protocol::Push {
                timeout(IDLE, session.send.write_all(&[READY]))
                    .await
                    .context("authorization response timed out")??;
            }
            self.run(session, binding, progress).await
        }
        .await;
        close(endpoint, result).await
    }

    async fn connect(
        self,
        ticket: &str,
        ip: Option<IpAddr>,
        progress: impl FnMut(u64, u64),
    ) -> Result<Report> {
        let protocol = match self {
            Self::Upload(..) => Protocol::Push,
            Self::Download(_) => Protocol::Pull,
        };
        let (addr, token) = Ticket::decode(ticket, protocol).context("invalid ticket")?;
        let start = Instant::now();
        let endpoint = bind(ip, None).await?;
        let binding = start.elapsed();
        let result = async {
            let start = Instant::now();
            let conn = timeout(IDLE, endpoint.connect(addr, protocol.alpn()))
                .await
                .context(ConnectionFailure::Timeout)?
                .context(ConnectionFailure::Unreachable)?;
            let handshake = start.elapsed();
            let (mut send, mut recv) = timeout(IDLE, conn.open_bi())
                .await
                .context("stream open timed out")??;
            timeout(IDLE, send.write_all(&token))
                .await
                .context("authorization timed out")??;
            if protocol == Protocol::Push {
                // Do not upload even the file length until the receiver accepts our token.
                let mut response = [0];
                timeout(IDLE, recv.read_exact(&mut response))
                    .await
                    .context("authorization response timed out")?
                    .context("receiver rejected ticket or closed")?;
                ensure!(response == [READY], "receiver did not authorize upload");
            }
            self.run(
                Session {
                    conn,
                    send,
                    recv,
                    handshake,
                },
                binding,
                progress,
            )
            .await
        }
        .await;
        close(endpoint, result).await
    }

    async fn run(
        self,
        session: Session,
        binding: Duration,
        progress: impl FnMut(u64, u64),
    ) -> Result<Report> {
        let Session {
            conn,
            mut send,
            mut recv,
            handshake,
        } = session;
        match self {
            Self::Upload(file, bytes) => {
                let payload = transfer::upload(file, bytes, &mut send, progress).await?;
                let selected = route(&conn);
                let start = Instant::now();
                send.finish()?;
                let ack = timeout(IDLE, recv.read_to_end(32))
                    .await
                    .context("save confirmation timed out")?
                    .context("receiver did not confirm save")?;
                ensure!(
                    ack == payload.digest.as_bytes(),
                    "invalid save confirmation"
                );
                let mut report =
                    Report::new(selected, binding, handshake, payload, start.elapsed());
                let start = Instant::now();
                // Allow QUIC to acknowledge the receiver's FIN before releasing the endpoint.
                let _ = timeout(Duration::from_secs(2), conn.closed()).await;
                report.shutdown = start.elapsed();
                Ok(report)
            }
            Self::Download(destination) => {
                let payload = transfer::download(&mut recv, destination, progress).await?;
                let selected = route(&conn);
                let start = Instant::now();
                let confirm = async {
                    send.write_all(payload.digest.as_bytes()).await?;
                    send.finish()?;
                    ensure!(
                        send.stopped().await?.is_none(),
                        "sender stopped confirmation"
                    );
                    Ok::<_, anyhow::Error>(())
                };
                timeout(IDLE, confirm)
                    .await
                    .context("file saved but confirmation timed out")?
                    .context("file saved but confirmation failed")?;
                Ok(Report::new(
                    selected,
                    binding,
                    handshake,
                    payload,
                    start.elapsed(),
                ))
            }
        }
    }
}

async fn close(endpoint: Endpoint, result: Result<Report>) -> Result<Report> {
    let start = Instant::now();
    endpoint.close().await;
    result.map(|mut report| {
        report.shutdown += start.elapsed();
        report
    })
}

/// Issue a sender ticket and upload to the first authorized receiver.
pub async fn send(
    source: &Path,
    ip: Option<IpAddr>,
    ready: impl FnOnce(&str) -> Result<()>,
    progress: impl FnMut(u64, u64),
) -> Result<Report> {
    Transfer::source(source)
        .await?
        .listen(ip, ready, progress)
        .await
}

/// Connect to a sender ticket and save a verified file without overwriting.
pub async fn receive(
    ticket: &str,
    destination: &Path,
    ip: Option<IpAddr>,
    progress: impl FnMut(u64, u64),
) -> Result<Report> {
    Transfer::destination(destination)?
        .connect(ticket, ip, progress)
        .await
}

/// Issue a five-minute receiver ticket. Give it only to the intended sender.
pub async fn receive_listen(
    destination: &Path,
    ip: Option<IpAddr>,
    ready: impl FnOnce(&str) -> Result<()>,
    progress: impl FnMut(u64, u64),
) -> Result<Report> {
    Transfer::destination(destination)?
        .listen(ip, ready, progress)
        .await
}

/// Upload a regular file using an outbound connection to a receiver ticket.
pub async fn send_to(
    source: &Path,
    ticket: &str,
    ip: Option<IpAddr>,
    progress: impl FnMut(u64, u64),
) -> Result<Report> {
    Transfer::source(source)
        .await?
        .connect(ticket, ip, progress)
        .await
}
