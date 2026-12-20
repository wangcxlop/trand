//! A lobby lives until a single pairing succeeds or the user cancels it.
//! Dropping the future also drops the listener, invitation and reverse retries.
mod discovery;
#[cfg(test)]
mod tests;
mod verify;
use crate::{Protocol, TICKET_LIFETIME, Ticket, chat::Conversation, endpoint};
use anyhow::{Context, Result, bail, ensure};
use discovery::{Found, Radio};
use iroh::{EndpointAddr, EndpointId, endpoint::Connection};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, net::IpAddr, sync::Arc, time::Duration};
use tokio::{
    sync::mpsc,
    time::{Instant, timeout},
};

type Secret = [u8; 32];
const PAIR: Protocol = Protocol::Pair;
const DIRECT: Duration = Duration::from_secs(4);
const REVERSE: Duration = Duration::from_secs(10);

/// Implementations protect the entire record using the current OS user.
pub trait Vault: Send + Sync + 'static {
    fn load(&self) -> Result<Option<Vec<u8>>>;
    fn save(&self, bytes: &[u8]) -> Result<()>;
}

#[derive(Serialize, Deserialize)]
struct Trust {
    name: String,
    key: Secret,
    #[serde(default)]
    last_ip: Option<IpAddr>,
}
#[derive(Serialize, Deserialize)]
struct Profile {
    name: String,
    trusted: Vec<Trust>,
}

#[derive(Clone, Serialize)]
pub struct Peer {
    pub id: String,
    pub name: String,
    pub platform: String,
}

#[derive(Deserialize)]
#[serde(tag = "action", content = "value", rename_all = "camelCase")]
pub enum Action {
    Rename(String),
    Forget(usize),
    Show,
    Dial(String),
    Scan(String),
    Confirm(bool),
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Event {
    Profile { name: String, trusted: Vec<String> },
    Devices { peers: Vec<Peer> },
    Qr { ticket: String },
    Connecting { reverse: bool },
    Verify { name: String, code: String },
    Waiting,
    Warning { message: &'static str },
}

fn valid_name(s: &str) -> bool {
    s == s.trim()
        && !s.is_empty()
        && s.chars().count() <= 24
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

struct Lobby<F> {
    profile: Profile,
    vault: Arc<dyn Vault>,
    input: mpsc::Receiver<Action>,
    notify: F,
}

impl<F: Fn(Event)> Lobby<F> {
    async fn persist(&self) -> Result<()> {
        let bytes = serde_json::to_vec(&self.profile)?;
        let vault = self.vault.clone();
        tokio::task::spawn_blocking(move || vault.save(&bytes)).await?
    }
    fn profile(&self) {
        (self.notify)(Event::Profile {
            name: self.profile.name.clone(),
            trusted: self
                .profile
                .trusted
                .iter()
                .map(|t| t.name.clone())
                .collect(),
        });
    }
}

pub async fn run(
    ip: Option<IpAddr>,
    vault: Arc<dyn Vault>,
    input: mpsc::Receiver<Action>,
    notify: impl Fn(Event) + Send + Sync,
) -> Result<Conversation> {
    let storage = vault.clone();
    let loaded = tokio::task::spawn_blocking(move || storage.load()).await?;
    let profile = match loaded {
        Ok(Some(data)) => serde_json::from_slice(&data)?,
        other => {
            if other.is_err() {
                notify(Event::Warning {
                    message: "无法读取安全存储，已禁用自动信任",
                });
            }
            Profile {
                name: format!("Trand · {}", std::env::consts::OS),
                trusted: vec![],
            }
        }
    };
    let mut lobby = Lobby {
        profile,
        vault,
        input,
        notify,
    };
    lobby.profile();
    let ep = endpoint::bind(ip, Some(PAIR)).await?;
    let addrs = endpoint::addresses(&ep, ip)?;
    let mut radio = Radio::open(ep.id(), &addrs).ok();
    if radio.is_none() {
        (lobby.notify)(Event::Warning {
            message: "附近发现不可用，可扫码或粘贴邀请",
        });
    }
    let mut peers: HashMap<String, (Peer, EndpointAddr, Instant)> = HashMap::new();
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut qr = None;
    let mut deadline = None;
    let (conn, initiator, key) = loop {
        let key = qr.unwrap_or([0; 32]);
        let name = lobby.profile.name.clone();
        tokio::select! {
            _=tick.tick()=>{
                if deadline.is_some_and(|t|Instant::now()>=t){bail!("expired")}
                if qr.is_none() {
                    peers.retain(|_,(_,_,seen)|seen.elapsed()<Duration::from_secs(7));
                    let mut list:Vec<_>=peers.values().map(|(p,_,_)|p.clone()).collect();
                    list.sort_by(|a,b|(&a.name,&a.id).cmp(&(&b.name,&b.id)));
                    (lobby.notify)(Event::Devices{peers:list});
                }
                if let Some(r)=&radio{
                    r.announce(&name,None).await;
                    if qr.is_none(){ r.locate(&lobby.profile.trusted).await; }
                }
            }
            event=async {
                match &mut radio{
                    Some(r)=>r.receive(&name,&key,&lobby.profile.trusted).await,
                    None=>std::future::pending().await
                }
            }=>{
                match event?{
                    Some(Found::Device(p,a)) if peers.len()<64 || peers.contains_key(&p.id)=>{
                        peers.insert(p.id.clone(),(p,a,Instant::now()));
                    }
                    Some(Found::Reverse(a))=>{
                        if let Ok(Ok(conn))=timeout(DIRECT,ep.connect(a,PAIR.alpn())).await{
                            break (conn,false,key)
                        }
                    }
                    _=>{}
                }
            }
            incoming=ep.accept()=>{
                if let Ok(Ok(conn))=timeout(DIRECT,async{incoming.context("listener closed")?.await.map_err(anyhow::Error::from)}).await{
                    break (conn,false,key)
                }
            }
            action=lobby.input.recv()=>{
                let target=match action.context("cancelled")?{
                    Action::Rename(s) if valid_name(&s) && qr.is_none()=>{
                        let old=std::mem::replace(&mut lobby.profile.name,s);
                        if lobby.persist().await.is_err(){lobby.profile.name=old;(lobby.notify)(Event::Warning{message:"保存失败，请检查系统安全存储"});}
                        lobby.profile();continue
                    }
                    Action::Forget(i) if i<lobby.profile.trusted.len() && qr.is_none()=>{
                        let old=lobby.profile.trusted.remove(i);
                        if lobby.persist().await.is_err(){lobby.profile.trusted.insert(i,old);(lobby.notify)(Event::Warning{message:"撤销失败，请检查系统安全存储"});}
                        lobby.profile();continue
                    }
                    Action::Show if qr.is_none()=>{
                        let ticket=Ticket::new(ep.id(),addrs.clone())?;
                        qr=Some(ticket.token);
                        deadline=Some(Instant::now()+TICKET_LIFETIME);
                        (lobby.notify)(Event::Qr{ticket:ticket.encode(PAIR)?});
                        continue
                    }
                    Action::Scan(t)=>Ticket::decode(t.trim(),PAIR)?,
                    Action::Dial(id)=>(peers.get(&id).context("peer left")?.1.clone(),[0;32]),
                    _=>continue,
                };
                ensure!(target.0.id!=ep.id(),"self");
                (lobby.notify)(Event::Connecting{reverse:false});
                let remote=target.0.id;
                if let Ok(Ok(conn))=timeout(DIRECT,ep.connect(target.0.clone(),PAIR.alpn())).await {
                    break (conn,true,target.1)
                }
                (lobby.notify)(Event::Connecting{reverse:true});
                let r=radio.as_ref().context("reverse unavailable")?;
                let conn=timeout(REVERSE,async {
                    let mut retry=tokio::time::interval(Duration::from_millis(850));
                    loop {
                        tokio::select!{
                            _=retry.tick()=>r.announce(&name,Some((&target.0,target.1))).await,
                            incoming=ep.accept()=>{
                                if let Ok(c)=incoming.context("listener closed")?.await
                                    && c.remote_id()==remote {return Ok::<_,anyhow::Error>(c)}
                            }
                        }
                    }
                }).await??;
                break (conn,true,target.1)
            }
        }
    };
    drop(radio);
    ensure!(deadline.is_none_or(|t| Instant::now() < t), "expired");
    timeout(Duration::from_secs(90), lobby.verify(&conn, initiator, key)).await??;
    Ok(Conversation { endpoint: ep, conn })
}
