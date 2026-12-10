use std::net::SocketAddr;

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use iroh::{EndpointAddr, EndpointId};
use serde::{Deserialize, Serialize};

use crate::endpoint::local;

const PREFIX: &str = "trand1-";
const MAX_ADDRESSES: usize = 16;

// Never derive Debug or include the incoming ticket in diagnostics. It grants file access.
#[derive(Serialize, Deserialize)]
pub(crate) struct Ticket {
    key: [u8; 32],
    addresses: Vec<SocketAddr>,
    pub(crate) token: [u8; 32],
}

impl Ticket {
    pub(crate) fn new(id: EndpointId, addresses: Vec<SocketAddr>) -> Result<Self> {
        ensure!(
            (1..=MAX_ADDRESSES).contains(&addresses.len()),
            "select one local address with --bind"
        );
        let mut token = [0; 32];
        getrandom::fill(&mut token)
            .map_err(|e| anyhow::anyhow!("cannot generate authorization token: {e}"))?;
        Ok(Self {
            key: *id.as_bytes(),
            addresses,
            token,
        })
    }

    pub(crate) fn encode(&self) -> Result<String> {
        let bytes = postcard::to_stdvec(self)?;
        Ok(format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes)))
    }

    pub(crate) fn decode(text: &str) -> Result<(EndpointAddr, [u8; 32])> {
        ensure!(text.len() <= 1024, "ticket too long");
        let raw = URL_SAFE_NO_PAD.decode(
            text.strip_prefix(PREFIX)
                .context("unsupported ticket version")?,
        )?;
        let (ticket, rest) = postcard::take_from_bytes::<Self>(&raw)?;
        ensure!(
            rest.is_empty() && (1..=MAX_ADDRESSES).contains(&ticket.addresses.len()),
            "invalid ticket data"
        );
        let mut addr = EndpointAddr::new(EndpointId::from_bytes(&ticket.key)?);
        for socket in ticket.addresses {
            ensure!(
                local(socket.ip()) && socket.port() != 0,
                "invalid LAN address"
            );
            addr = addr.with_ip_addr(socket);
        }
        Ok((addr, ticket.token))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;

    #[test]
    fn roundtrip_and_reject_bad_tickets() {
        let id = SecretKey::from_bytes(&[7; 32]).public();
        let addr = "192.168.2.3:1234".parse().unwrap();
        let mut ticket = Ticket::new(id, vec![addr]).unwrap();
        let text = ticket.encode().unwrap();
        let (decoded, token) = Ticket::decode(&text).unwrap();
        assert_eq!(decoded, EndpointAddr::new(id).with_ip_addr(addr));
        assert_eq!(ticket.token, token);
        for invalid in [
            "",
            "trand1-!",
            &text[1..],
            &text[..text.len() - 1],
            &format!("{text}AAA"),
            &"x".repeat(1025),
        ] {
            assert!(Ticket::decode(invalid).is_err());
        }
        for invalid in ["192.168.1.1:0", "198.18.0.1:123", "8.8.8.8:53"] {
            ticket.addresses = vec![invalid.parse().unwrap()];
            assert!(Ticket::decode(&ticket.encode().unwrap()).is_err());
        }
    }
}
