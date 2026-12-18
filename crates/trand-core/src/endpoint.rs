use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use iroh::{
    Endpoint, RelayMode,
    endpoint::{Connection, presets},
};
use tokio::time::timeout;

use crate::ticket::Protocol;
pub(crate) const IDLE: Duration = Duration::from_secs(30);

pub(crate) fn local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_unique_local() || ip.is_loopback(),
    }
}

pub(crate) async fn bind(ip: Option<IpAddr>, listener: Option<Protocol>) -> Result<Endpoint> {
    let mut builder = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .clear_address_lookup();
    if let Some(protocol) = listener {
        builder = builder.alpns(vec![protocol.alpn().to_vec()]);
    }
    if let Some(ip) = ip {
        ensure!(local(ip), "bind requires a private LAN or loopback IP");
        builder = builder
            .clear_ip_transports()
            .bind_addr(SocketAddr::new(ip, 0))?;
    }
    timeout(IDLE, builder.bind())
        .await
        .context("binding timed out")?
        .context("cannot bind local UDP socket")
}

pub(crate) fn addresses(endpoint: &Endpoint, bind: Option<IpAddr>) -> Result<Vec<SocketAddr>> {
    // A specific local bind may be absent from the advertised list, notably loopback.
    let addresses: Vec<_> = if let Some(ip) = bind {
        endpoint
            .bound_sockets()
            .into_iter()
            .filter(|a| a.ip() == ip)
            .collect()
    } else {
        endpoint
            .addr()
            .ip_addrs()
            .copied()
            .filter(|a| local(a.ip()) && !a.ip().is_loopback() && a.port() != 0)
            .collect()
    };
    ensure!(
        !addresses.is_empty(),
        "no LAN address found, specify --bind <LAN_IP> or --bind {}",
        Ipv4Addr::LOCALHOST
    );
    Ok(addresses)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Direct,
    Relay,
    Unknown,
}

pub(crate) fn route(conn: &Connection) -> Route {
    match conn.paths().iter().find(|p| p.is_selected()) {
        Some(p) if p.is_relay() => Route::Relay,
        Some(_) => Route::Direct,
        None => Route::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lan_or_explicit_loopback() {
        for ip in [
            "192.168.1.8",
            "172.27.0.4",
            "10.0.0.3",
            "fd00::1",
            "127.0.0.1",
            "::1",
        ] {
            assert!(local(ip.parse().unwrap()));
        }
        for ip in [
            "198.18.0.1",
            "198.19.1.2",
            "0.0.0.0",
            "8.8.8.8",
            "::",
            "ff02::1",
        ] {
            assert!(!local(ip.parse().unwrap()));
        }
    }
}
