//! Controlled two-machine test only. Automatically saves one fixture to a fresh path.
use anyhow::{Result, ensure};
use std::{
    io::Write,
    path::Path,
    time::{Duration, Instant},
};
use trand_core::chat::{Conversation, Incoming, MAX_TEXT};
use trand_core::nearby::{self, Action, Event, Vault};

#[derive(Default)]
struct Volatile(std::sync::Mutex<Option<Vec<u8>>>);
impl Vault for Volatile {
    fn load(&self) -> Result<Option<Vec<u8>>> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn save(&self, bytes: &[u8]) -> Result<()> {
        *self.0.lock().unwrap() = Some(bytes.to_vec());
        Ok(())
    }
}

async fn pair(
    vault: std::sync::Arc<Volatile>,
    host: bool,
    ip: Option<std::net::IpAddr>,
) -> Result<Conversation> {
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    if host {
        tx.send(Action::Show).await?;
    } else {
        let mut t = String::new();
        std::io::stdin().read_line(&mut t)?;
        tx.send(Action::Scan(t)).await?;
    }
    let active = std::sync::atomic::AtomicBool::new(false);
    nearby::run(ip, vault, rx, |event| {
        use std::sync::atomic::Ordering::Relaxed;
        match event {
            Event::Qr { ticket } => {
                active.store(true, Relaxed);
                println!("{ticket}");
                let _ = std::io::stdout().flush();
            }
            Event::Connecting { reverse } => {
                active.store(true, Relaxed);
                eprintln!("reverse={reverse}");
            }
            Event::Verify { .. } if active.load(Relaxed) => {
                let _ = tx.try_send(Action::Confirm(true));
            }
            _ => {}
        }
    })
    .await
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    if args.len() == 3 && args[1] == "observe" {
        let (_tx, rx) = tokio::sync::mpsc::channel(1);
        let task = nearby::run(
            Some(args[2].parse()?),
            std::sync::Arc::new(Volatile::default()),
            rx,
            |e| match e {
                Event::Devices { peers } => println!("nearby={}", peers.len()),
                Event::Warning { message } => eprintln!("{message}"),
                _ => {}
            },
        );
        let _ = tokio::time::timeout(Duration::from_secs(12), task).await;
        return Ok(());
    }
    ensure!(args.len() == 5, "host|join IP input output");
    let host = matches!(args[1].as_str(), "host" | "pair-host");
    ensure!(host || matches!(args[1].as_str(), "join" | "pair-join" | "profile"));
    let ip = Some(args[2].parse()?);
    let vault = std::sync::Arc::new(Volatile::default());
    let c = if args[1].starts_with("pair-") {
        pair(vault.clone(), host, ip).await?
    } else if host {
        Conversation::host(ip, |ticket| {
            println!("{ticket}");
            std::io::stdout().flush()?;
            Ok(())
        })
        .await?
    } else {
        let mut ticket = String::new();
        std::io::stdin().read_line(&mut ticket)?;
        Conversation::join(ticket.trim(), ip).await?
    };
    let start = Instant::now();
    if args[1] == "profile" {
        let mode = args[3].as_str();
        println!("route={:?}", c.route());
        if matches!(mode, "text" | "mixed") {
            let body = "x".repeat(MAX_TEXT - 1);
            let out = format!("0{body}");
            let ((), Incoming::Text(t)) = tokio::try_join!(c.send_text(&out), c.next())? else {
                anyhow::bail!("expected text")
            };
            ensure!(t == format!("1{body}"));
        }
        if !matches!(mode, "idle" | "text") {
            ensure!(matches!(
                mode,
                "file" | "mixed" | "delay" | "reject" | "expire" | "cancel" | "disconnect"
            ));
            let Incoming::File(f) = c.next().await? else {
                anyhow::bail!("expected file")
            };
            if mode == "disconnect" {
                c.close().await;
                return Ok(());
            } else if mode == "cancel" {
                ensure!(
                    tokio::time::timeout(Duration::from_secs(30), c.next())
                        .await?
                        .is_err()
                );
                return Ok(());
            } else if mode == "reject" {
                f.decline().await?;
            } else if mode == "expire" {
                tokio::time::sleep(Duration::from_secs(302)).await;
            } else {
                if mode == "delay" {
                    tokio::time::sleep(Duration::from_secs(35)).await;
                }
                let begin = Instant::now();
                let hash = f.accept(Path::new(&args[4]), |_, _| {}).await?;
                println!("digest={hash} elapsed={:?}", begin.elapsed());
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(45), c.next()).await?;
        c.close().await;
        return Ok(());
    }
    for body in [
        "你好 🌏\nhttps://example.org",
        "fn main() {\n}\n",
        &"x".repeat(MAX_TEXT - 1),
    ] {
        let out = format!("{}{body}", u8::from(host));
        let ((), Incoming::Text(t)) = tokio::try_join!(c.send_text(&out), c.next())? else {
            anyhow::bail!("expected text")
        };
        ensure!(t == format!("{}{body}", u8::from(!host)));
    }
    println!(
        "route={:?} duplex=3 elapsed={:?}",
        c.route(),
        start.elapsed()
    );
    for sending in [host, !host] {
        let start = Instant::now();
        let hash = if sending {
            c.send_file(Path::new(&args[3]), |_, _| {}).await?.unwrap()
        } else {
            let Incoming::File(f) = c.next().await? else {
                anyhow::bail!("expected file")
            };
            f.accept(Path::new(&args[4]), |_, _| {}).await?
        };
        println!(
            "sending={sending} digest={hash} elapsed={:?}",
            start.elapsed()
        );
    }
    if host {
        ensure!(matches!(c.next().await?,Incoming::Text(s) if s=="done"));
        ensure!(
            tokio::time::timeout(Duration::from_secs(10), c.next())
                .await?
                .is_err()
        );
    } else {
        c.send_text("done").await?;
    }
    c.close().await;
    if args[1].starts_with("pair-") {
        let start = Instant::now();
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        let dialed = std::sync::atomic::AtomicBool::new(false);
        let reconnect = nearby::run(ip, vault, rx, |event| match event {
            Event::Devices { peers } if !peers.is_empty() => {
                println!("rediscovered={} elapsed={:?}", peers.len(), start.elapsed());
                if !host
                    && peers.len() == 1
                    && !dialed.swap(true, std::sync::atomic::Ordering::Relaxed)
                {
                    let _ = tx.try_send(Action::Dial(peers[0].id.clone()));
                }
            }
            Event::Verify { .. } => eprintln!("unexpected verification"),
            Event::Warning { message } => eprintln!("{message}"),
            _ => {}
        });
        let again = tokio::time::timeout(Duration::from_secs(15), reconnect).await??;
        println!("trusted={:?} elapsed={:?}", again.route(), start.elapsed());
        tokio::time::sleep(Duration::from_millis(500)).await;
        again.close().await;
    }
    Ok(())
}
