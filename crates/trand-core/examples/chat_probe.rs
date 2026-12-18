//! Controlled two-machine test only. Automatically saves one fixture to a fresh path.
use anyhow::{Result, ensure};
use std::{
    io::Write,
    path::Path,
    time::{Duration, Instant},
};
use trand_core::chat::{Conversation, Incoming, MAX_TEXT};

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    ensure!(args.len() == 5, "host|join IP input output");
    let host = args[1] == "host";
    ensure!(host || args[1] == "join");
    let ip = Some(args[2].parse()?);
    let c = if host {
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
    Ok(())
}
