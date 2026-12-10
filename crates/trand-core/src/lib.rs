//! One-shot, ticket-authenticated LAN file transfers.
mod endpoint;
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
use endpoint::{ALPN, IDLE, bind, route};
use ticket::Ticket;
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

/// Issue a short-lived bearer ticket and upload one regular file to the first authorized peer.
/// The ready callback should hand the ticket only to the intended recipient.
pub async fn send(
    source: &Path,
    ip: Option<IpAddr>,
    ready: impl FnOnce(&str) -> Result<()>,
    progress: impl FnMut(u64, u64),
) -> Result<Report> {
    let file = File::open(source).await.context("cannot open input")?;
    let meta = file.metadata().await?;
    ensure!(meta.is_file(), "input must be a regular file");
    let start = Instant::now();
    let endpoint = bind(ip, true).await?;
    let binding = start.elapsed();
    let result = async {
        let ticket = Ticket::new(endpoint.id(), endpoint::addresses(&endpoint, ip)?)?;
        ready(&ticket.encode()?)?;
        let Session {
            conn,
            mut send,
            mut recv,
            handshake,
        } = timeout(
            Duration::from_secs(300),
            authenticate(&endpoint, ticket.token),
        )
        .await
        .context("ticket expired waiting for an authorized receiver")??;
        let payload = transfer::upload(file, meta.len(), &mut send, progress).await?;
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
        let mut report = Report::new(selected, binding, handshake, payload, start.elapsed());
        let start = Instant::now();
        // Allow QUIC to acknowledge the receiver's FIN before releasing the endpoint.
        let _ = timeout(Duration::from_secs(2), conn.closed()).await;
        report.shutdown = start.elapsed();
        Ok(report)
    }
    .await;
    let start = Instant::now();
    endpoint.close().await;
    result.map(|mut report| {
        report.shutdown += start.elapsed();
        report
    })
}

/// Save a verified file to a new path, then confirm its digest to the sender.
pub async fn receive(
    ticket: &str,
    destination: &Path,
    ip: Option<IpAddr>,
    progress: impl FnMut(u64, u64),
) -> Result<Report> {
    let (addr, token) = Ticket::decode(ticket).context("invalid ticket")?;
    ensure!(!destination.try_exists()?, "destination already exists");
    let start = Instant::now();
    let endpoint = bind(ip, false).await?;
    let binding = start.elapsed();
    let result = async {
        let start = Instant::now();
        let conn = timeout(IDLE, endpoint.connect(addr, ALPN))
            .await
            .context("handshake timed out")?
            .context("cannot connect to sender")?;
        let handshake = start.elapsed();
        let (mut send, mut recv) = timeout(IDLE, conn.open_bi())
            .await
            .context("stream open timed out")??;
        timeout(IDLE, send.write_all(&token))
            .await
            .context("authorization timed out")??;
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
    .await;
    let start = Instant::now();
    endpoint.close().await;
    result.map(|mut report| {
        report.shutdown = start.elapsed();
        report
    })
}
