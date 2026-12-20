use super::*;
use std::{net::Ipv4Addr, sync::Mutex};
use tokio::{
    sync::mpsc::{Sender, UnboundedReceiver},
    task::JoinHandle,
};

const IP: Option<IpAddr> = Some(IpAddr::V4(Ipv4Addr::LOCALHOST));
#[derive(Default)]
struct Memory(Mutex<Option<Vec<u8>>>);
impl Vault for Memory {
    fn load(&self) -> Result<Option<Vec<u8>>> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn save(&self, b: &[u8]) -> Result<()> {
        *self.0.lock().unwrap() = Some(b.to_vec());
        Ok(())
    }
}
struct Client {
    actions: Sender<Action>,
    events: UnboundedReceiver<Event>,
    task: JoinHandle<Result<Conversation>>,
}
impl Client {
    fn open(v: Arc<Memory>) -> Self {
        let (actions, rx) = mpsc::channel(16);
        let (tx, events) = mpsc::unbounded_channel();
        let task = tokio::spawn(run(IP, v, rx, move |e| {
            let _ = tx.send(e);
        }));
        Self {
            actions,
            events,
            task,
        }
    }
    async fn next(&mut self) -> Event {
        loop {
            let e = timeout(Duration::from_secs(7), self.events.recv())
                .await
                .unwrap()
                .expect("missing event");
            if !matches!(
                e,
                Event::Devices { .. } | Event::Connecting { .. } | Event::Warning { .. }
            ) {
                return e;
            }
        }
    }
    async fn show(&mut self) -> String {
        self.actions.send(Action::Show).await.unwrap();
        let Event::Qr { ticket } = self.next().await else {
            panic!()
        };
        ticket
    }
}

#[tokio::test]
async fn mutual_consent_trust_reconnect_and_revoke() -> Result<()> {
    let left = Arc::new(Memory::default());
    let right = Arc::new(Memory::default());
    for round in 0..4 {
        let mut a = Client::open(left.clone());
        let mut b = Client::open(right.clone());
        for client in [&mut a, &mut b] {
            let Event::Profile { trusted, .. } = client.next().await else {
                panic!()
            };
            assert_eq!(trusted.len(), usize::from(round >= 2));
        }
        if round == 3 {
            a.actions.send(Action::Forget(0)).await?;
            assert!(matches!(a.next().await,Event::Profile{trusted,..} if trusted.is_empty()));
        }
        let ticket = a.show().await;
        b.actions.send(Action::Scan(ticket)).await?;
        if round != 2 {
            let Event::Verify { code, .. } = a.next().await else {
                panic!()
            };
            let Event::Verify { code: other, .. } = b.next().await else {
                panic!()
            };
            assert_eq!(code, other);
            assert_eq!(code.len(), 4);
            a.actions.send(Action::Confirm(true)).await?;
            assert!(matches!(a.next().await, Event::Waiting));
            assert!(!a.task.is_finished());
            b.actions.send(Action::Confirm(round == 1)).await?;
        }
        let x = timeout(Duration::from_secs(6), a.task).await???;
        let y = timeout(Duration::from_secs(6), b.task).await???;
        let (_, received) = tokio::try_join!(x.send_text("test"), y.next())?;
        assert!(matches!(received,crate::chat::Incoming::Text(t) if t=="test"));
        x.close().await;
    }
    Ok(())
}

#[tokio::test]
async fn forged_qr_never_reaches_confirmation() -> Result<()> {
    let mut host = Client::open(Arc::default());
    let mut client = Client::open(Arc::default());
    host.next().await;
    client.next().await;
    let (addr, _) = Ticket::decode(&host.show().await, PAIR)?;
    let forged = Ticket::new(addr.id, addr.ip_addrs().copied().collect())?.encode(PAIR)?;
    client.actions.send(Action::Scan(forged)).await?;
    assert!(
        timeout(Duration::from_secs(8), client.task)
            .await??
            .is_err()
    );
    assert!(timeout(Duration::from_secs(8), host.task).await??.is_err());
    Ok(())
}

#[test]
fn invalid_names_are_not_advertised() {
    for name in ["", " x", "a\nb", "\u{202e}abc", &"字".repeat(25)] {
        assert!(!valid_name(name));
    }
}
