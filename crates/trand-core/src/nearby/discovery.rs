//! No persistent identity or bearer credential is sent on the LAN.
use super::*;
use socket2::{Domain, Protocol as SocketProtocol, SockRef, Socket, Type};
use std::net::{Ipv4Addr, SocketAddr};
use tokio::net::UdpSocket;

const GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 84, 68);
const PORT: u16 = 49361;
const PREFIX: &[u8] = b"TRAND1\0";
const MAX: usize = 768;

#[derive(Serialize, Deserialize)]
struct Notice {
    id: [u8; 32],
    port: u16,
    name: String,
    platform: String,
    kind: Kind,
}

#[derive(Serialize, Deserialize)]
enum Kind {
    Announce,
    Reply,
    Reverse { target: [u8; 32], mac: [u8; 32] },
    Locate { mac: Secret },
}

pub(super) enum Found {
    Device(Peer, EndpointAddr),
    Reverse(EndpointAddr),
}

pub(super) struct Radio {
    socket: UdpSocket,
    interfaces: Vec<(Ipv4Addr, u16)>,
    id: EndpointId,
    // Limit unicast replies to avoid responding to every repeated datagram.
    replies: HashMap<IpAddr, Instant>,
}

fn proof(token: &Secret, target: &Secret, id: &Secret, port: u16) -> Secret {
    let mut h = blake3::Hasher::new_keyed(token);
    h.update(b"trand reverse 1");
    h.update(target);
    h.update(id);
    h.update(&port.to_be_bytes());
    *h.finalize().as_bytes()
}

impl Radio {
    pub fn open(id: EndpointId, addresses: &[SocketAddr]) -> Result<Self> {
        let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(SocketProtocol::UDP))?;
        sock.set_reuse_address(true)?;
        #[cfg(unix)]
        sock.set_reuse_port(true)?;
        sock.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, PORT)).into())?;
        sock.set_multicast_ttl_v4(1)?;
        sock.set_broadcast(true)?;
        sock.set_nonblocking(true)?;
        let mut interfaces = Vec::new();
        for addr in addresses {
            if let SocketAddr::V4(v) = addr {
                let ip = *v.ip();
                if sock.join_multicast_v4(&GROUP, &ip).is_ok() {
                    interfaces.push((ip, v.port()));
                }
            }
        }
        ensure!(!interfaces.is_empty(), "no multicast interface");
        Ok(Self {
            socket: UdpSocket::from_std(sock.into())?,
            interfaces,
            id,
            replies: HashMap::new(),
        })
    }

    pub async fn announce(&self, name: &str, reverse: Option<(&EndpointAddr, Secret)>) {
        for &(ip, port) in &self.interfaces {
            if SockRef::from(&self.socket)
                .set_multicast_if_v4(&ip)
                .is_err()
            {
                continue;
            }
            let kind = match reverse {
                None => Kind::Announce,
                Some((target, key)) => {
                    let signal = || Kind::Reverse {
                        target: *target.id.as_bytes(),
                        mac: proof(&key, target.id.as_bytes(), self.id.as_bytes(), port),
                    };
                    for addr in target.ip_addrs().filter(|a| a.is_ipv4()) {
                        self.send(name, signal(), port, SocketAddr::new(addr.ip(), PORT))
                            .await;
                    }
                    signal()
                }
            };
            self.send(name, kind, port, (GROUP, PORT).into()).await;
            if reverse.is_none() && !ip.is_loopback() {
                self.send(
                    name,
                    Kind::Announce,
                    port,
                    (Ipv4Addr::BROADCAST, PORT).into(),
                )
                .await;
            }
        }
    }

    async fn send(&self, name: &str, kind: Kind, port: u16, to: SocketAddr) {
        let ad = Notice {
            id: *self.id.as_bytes(),
            port,
            name: name.to_owned(),
            platform: std::env::consts::OS.into(),
            kind,
        };
        if let Ok(bytes) = postcard::to_stdvec(&ad) {
            let _ = self.socket.send_to(&[PREFIX, &bytes].concat(), to).await;
        }
    }

    // Reuse only addresses learned from a verified connection. The anonymous
    // query changes with the ephemeral endpoint. Trust is rechecked over QUIC.
    pub(super) async fn locate(&self, trusted: &[Trust]) {
        let port = self.interfaces[0].1;
        for record in trusted {
            if let Some(ip @ IpAddr::V4(_)) = record.last_ip.filter(|ip| endpoint::local(*ip)) {
                let mac = proof(&record.key, &[0; 32], self.id.as_bytes(), port);
                self.send(
                    "Trand",
                    Kind::Locate { mac },
                    port,
                    SocketAddr::new(ip, PORT),
                )
                .await;
            }
        }
    }

    pub(super) async fn receive(
        &mut self,
        name: &str,
        key: &Secret,
        trusted: &[Trust],
    ) -> Result<Option<Found>> {
        let mut buf = [0; MAX + 1];
        let (n, src) = self.socket.recv_from(&mut buf).await?;
        if n > MAX
            || !endpoint::local(src.ip())
            || src.port() != PORT
            || !buf[..n].starts_with(PREFIX)
        {
            return Ok(None);
        }
        let Ok((ad, [])) = postcard::take_from_bytes::<Notice>(&buf[PREFIX.len()..n]) else {
            return Ok(None);
        };
        let Ok(id) = EndpointId::from_bytes(&ad.id) else {
            return Ok(None);
        };
        if id == self.id || ad.port == 0 || !valid_name(&ad.name) || !valid_name(&ad.platform) {
            return Ok(None);
        }
        let addr = EndpointAddr::new(id).with_ip_addr(SocketAddr::new(src.ip(), ad.port));
        match ad.kind {
            Kind::Locate { mac } => {
                if let Some(record) = trusted.iter().find(|t| {
                    blake3::Hash::from_bytes(proof(&t.key, &[0; 32], &ad.id, ad.port)) == mac
                }) {
                    self.send(name, Kind::Reply, self.interfaces[0].1, src)
                        .await;
                    return Ok(Some(Found::Device(
                        Peer {
                            id: id.to_string(),
                            name: record.name.clone(),
                            platform: ad.platform,
                        },
                        addr,
                    )));
                }
                return Ok(None);
            }
            Kind::Reverse { target, mac } => {
                if target == *self.id.as_bytes()
                    && blake3::Hash::from_bytes(proof(key, &target, &ad.id, ad.port)) == mac
                {
                    return Ok(Some(Found::Reverse(addr)));
                }
                return Ok(None);
            }
            Kind::Announce => {
                self.replies
                    .retain(|_, t| t.elapsed() < Duration::from_secs(1));
                if self.replies.len() < 64
                    && self.replies.insert(src.ip(), Instant::now()).is_none()
                {
                    // Unicast reply can traverse a firewall's multicast response window.
                    for &(_, port) in &self.interfaces {
                        self.send(name, Kind::Reply, port, src).await;
                    }
                }
            }
            Kind::Reply => {}
        }
        Ok(Some(Found::Device(
            Peer {
                id: id.to_string(),
                name: ad.name,
                platform: ad.platform,
            },
            addr,
        )))
    }
}
