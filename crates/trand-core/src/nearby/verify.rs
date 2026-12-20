use super::*;
use iroh::endpoint::{RecvStream, SendStream};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Serialize, Deserialize)]
struct Hello {
    name: String,
    invitation: Secret,
    commitment: Secret,
    proofs: Vec<Secret>,
}

fn mac(key: &Secret, context: &Secret, initiator: bool, label: &[u8]) -> Secret {
    let mut h = blake3::Hasher::new_keyed(key);
    h.update(label);
    h.update(context);
    h.update(&[initiator as u8]);
    *h.finalize().as_bytes()
}

struct Channel(SendStream, RecvStream);
impl Channel {
    async fn exchange<T: Serialize + serde::de::DeserializeOwned>(
        &mut self,
        local: &T,
    ) -> Result<T> {
        let bytes = serde_json::to_vec(local)?;
        ensure!(bytes.len() <= 8192, "frame too large");
        self.0.write_u16(bytes.len() as u16).await?;
        self.0.write_all(&bytes).await?;
        let size = self.1.read_u16().await?;
        ensure!(size <= 8192, "oversized reply");
        let mut reply = vec![0; size as usize];
        self.1.read_exact(&mut reply).await?;
        Ok(serde_json::from_slice(&reply)?)
    }
}

impl<F: Fn(Event)> Lobby<F> {
    pub(super) async fn verify(
        &mut self,
        conn: &Connection,
        initiator: bool,
        token: Secret,
    ) -> Result<()> {
        let mut context = [0; 32];
        conn.export_keying_material(&mut context, b"EXPORTER-Trand-Pair-v1", b"")
            .map_err(|_| anyhow::anyhow!("channel binding failed"))?;
        let mut nonce = [0; 32];
        getrandom::fill(&mut nonce).map_err(|_| anyhow::anyhow!("randomness unavailable"))?;
        let records = &self.profile.trusted;
        let hello = Hello {
            name: self.profile.name.clone(),
            invitation: mac(&token, &context, initiator, b"invite"),
            commitment: mac(&nonce, &context, initiator, b"commit"),
            proofs: records
                .iter()
                .map(|r| mac(&r.key, &context, initiator, b"trusted"))
                .collect(),
        };
        let (mut ch, peer) = timeout(Duration::from_secs(6), async {
            let (send, recv) = if initiator {
                conn.open_bi().await?
            } else {
                conn.accept_bi().await?
            };
            let mut ch = Channel(send, recv);
            let peer = ch.exchange(&hello).await?;
            ensure!(
                valid_name(&peer.name) && peer.proofs.len() <= 32,
                "invalid hello"
            );
            ensure!(
                blake3::Hash::from_bytes(mac(&token, &context, !initiator, b"invite"))
                    == peer.invitation,
                "wrong invitation"
            );
            Ok::<_, anyhow::Error>((ch, peer))
        })
        .await??;
        let last_ip = conn
            .paths()
            .iter()
            .find(|path| path.is_selected())
            .and_then(|path| match path.remote_addr() {
                iroh::TransportAddr::Ip(addr) if endpoint::local(addr.ip()) => Some(addr.ip()),
                _ => None,
            });
        let matched = records.iter().position(|r| {
            let expected = blake3::Hash::from_bytes(mac(&r.key, &context, !initiator, b"trusted"));
            peer.proofs.iter().any(|p| expected == *p)
        });
        let known = matched.is_some();
        let remote_known = ch.exchange(&known).await?;
        if !(known && remote_known) {
            // Commit before revealing randomness so neither participant can
            // choose its nonce after learning the other's short comparison code.
            let other = ch.exchange(&nonce).await?;
            ensure!(
                blake3::Hash::from_bytes(mac(&other, &context, !initiator, b"commit"))
                    == peer.commitment,
                "invalid reveal"
            );
            let mut hasher = blake3::Hasher::new_keyed(&context);
            let (first, second) = if initiator {
                (nonce, other)
            } else {
                (other, nonce)
            };
            hasher.update(b"compare").update(&first).update(&second);
            let hash = hasher.finalize();
            let digits = u32::from_be_bytes(hash.as_bytes()[..4].try_into()?) % 10000;
            (self.notify)(Event::Verify {
                name: peer.name.clone(),
                code: format!("{digits:04}"),
            });
            let remember = loop {
                tokio::select! {
                    _=conn.closed()=>bail!("peer left"),
                    action=self.input.recv()=>if let Action::Confirm(save)=action.context("cancelled")?{break save}
                }
            };
            (self.notify)(Event::Waiting);
            let remote = ch.exchange(&remember).await?;
            if remember && remote {
                let key = blake3::derive_key("Trand paired devices v1", &context);
                let saved = if records.len() < 32 {
                    self.profile.trusted.push(Trust {
                        name: peer.name,
                        key,
                        last_ip,
                    });
                    if self.persist().await.is_err() {
                        self.profile.trusted.pop();
                        false
                    } else {
                        true
                    }
                } else {
                    false
                };
                let other_saved = ch.exchange(&saved).await?;
                if !saved || !other_saved {
                    if saved {
                        self.profile.trusted.pop();
                        self.persist().await?;
                    }
                    (self.notify)(Event::Warning {
                        message: "未能在两端保存信任，本次为临时连接",
                    });
                }
            }
        }
        if let Some(index) = matched.filter(|_| remote_known && last_ip.is_some())
            && self.profile.trusted[index].last_ip != last_ip
        {
            self.profile.trusted[index].last_ip = last_ip;
            self.persist().await?;
        }
        ensure!(ch.exchange(&true).await?, "not ready");
        ch.0.finish()?;
        ensure!(ch.1.read_to_end(0).await?.is_empty(), "trailing data");
        Ok(())
    }
}
