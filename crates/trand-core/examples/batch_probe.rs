//! LAN regression probe. Pipe the private host ticket to the joining process.
//! Both sides use disposable files and select 20 of 23 entries.
use anyhow::{Context, Result, ensure};
use std::{
    io::Write,
    path::Path,
    time::{Duration, Instant},
};
use trand_core::{
    batch::{Command, Event, Queue, Source, View},
    chat::{Conversation, Incoming},
};
async fn wait(q: &mut Queue, mut check: impl FnMut(&View) -> bool) -> Result<View> {
    loop {
        match q.events.recv().await.context("queue closed")? {
            Event::Notice(s) => anyhow::bail!("{s}"),
            Event::View(v) if check(&v) => return Ok(v),
            _ => (),
        }
    }
}
async fn send(q: &mut Queue, root: &Path, mb: u64) -> Result<()> {
    let mut files = Vec::new();
    for i in 0..23 {
        let path = root.join(format!("sample-{i}.bin"));
        std::fs::File::create_new(&path)?.set_len(if i == 0 { mb * 1048576 } else { 4096 })?;
        files.push(Source::local(path)?);
    }
    let start = Instant::now();
    q.input.send(Command::Send(files)).await?;
    let v = wait(q, |v| v.mine && !v.busy).await?;
    ensure!(
        v.rows.iter().filter(|t| t.state == "已保存").count() == 20,
        "{}",
        v.summary
    );
    eprintln!("send to receipt {:.3} s", start.elapsed().as_secs_f64());
    Ok(())
}
async fn receive(q: &mut Queue, root: &Path, mb: u64) -> Result<()> {
    let v = wait(q, |v| v.offer).await?;
    ensure!(v.rows.len() == 23);
    let out = root.join("received");
    std::fs::create_dir(&out)?;
    let now = Instant::now();
    q.input
        .send(Command::Accept(v.id, (0..20).collect(), out.clone()))
        .await?;
    let mut small = None;
    let end = wait(q, |b| {
        if b.id != v.id {
            return false;
        }
        if small.is_none() && b.rows[1..20].iter().all(|r| r.state == "已保存") {
            small = Some(now.elapsed().as_secs_f64());
        }
        !b.busy
    })
    .await?;
    eprintln!(
        "19 small files observed at {:.3} s",
        small.context("missing small files")?
    );
    let elapsed = now.elapsed().as_secs_f64();
    ensure!(out.read_dir()?.count() == 20, "{}", end.summary);
    let mut bytes = 0;
    for (i, t) in end.rows.iter().take(20).enumerate() {
        let mut f = std::fs::File::open(out.join(&t.name))?;
        let size = if i == 0 { mb * 1048576 } else { 4096 };
        ensure!(f.metadata()?.len() == size);
        let mut hash = blake3::Hasher::new();
        std::io::copy(&mut f, &mut hash)?;
        let mut expected = blake3::Hasher::new();
        std::io::copy(
            &mut std::io::Read::take(std::io::repeat(0), size),
            &mut expected,
        )?;
        ensure!(hash.finalize() == expected.finalize());
        bytes += size;
    }
    eprintln!(
        "20/23 verified {bytes} B {elapsed:.3} s {:.2} MiB/s",
        bytes as f64 / 1048576. / elapsed
    );
    Ok(())
}
#[tokio::main]
async fn main() -> Result<()> {
    let args = std::env::args().collect::<Vec<_>>();
    ensure!(
        (4..=5).contains(&args.len()),
        "host|join IP MiB [parallelism]"
    );
    let ip = Some(args[2].parse()?);
    let mb = args[3].parse()?;
    let host = args[1] == "host";
    let c = if host {
        Conversation::host(ip, |s| {
            println!("{s}");
            std::io::stdout().flush()?;
            Ok(())
        })
        .await?
    } else {
        let mut s = String::new();
        std::io::stdin().read_line(&mut s)?;
        Conversation::join(s.trim(), ip).await?
    };
    let mut q = Queue::with_parallelism(&c, None, args.get(4).map_or(Ok(3), |v| v.parse())?);
    let root = tempfile::tempdir()?;
    eprintln!("route {:?}", c.route());
    tokio::time::timeout(Duration::from_secs(600), async {
        if host {
            tokio::time::sleep(Duration::from_secs(1)).await;
            send(&mut q, root.path(), mb).await?;
            receive(&mut q, root.path(), mb).await?;
            ensure!(matches!(c.next().await?,Incoming::Text(s) if s=="done"));
            c.send_text("verified").await?;
        } else {
            receive(&mut q, root.path(), mb).await?;
            tokio::time::sleep(Duration::from_millis(400)).await;
            send(&mut q, root.path(), mb).await?;
            c.send_text("done").await?;
            ensure!(matches!(c.next().await?,Incoming::Text(s) if s=="verified"));
            // Let the host receive its text receipt and close the session.
            let _ = tokio::time::timeout(Duration::from_secs(5), c.next()).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    c.close().await;
    Ok(())
}
