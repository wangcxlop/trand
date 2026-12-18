use super::*;
use std::{fs, net::Ipv4Addr};
use tokio::sync::oneshot;

const LOCAL: Option<IpAddr> = Some(IpAddr::V4(Ipv4Addr::LOCALHOST));

#[cfg(windows)]
#[tokio::test]
#[ignore = "requires TRAND_BENCH_IP on a live LAN and a release build"]
async fn windows_bind_latency() -> Result<()> {
    let lan = std::env::var("TRAND_BENCH_IP")?.parse::<IpAddr>()?;
    ensure!(endpoint::local(lan) && !lan.is_loopback());
    for (mode, ip) in [("lan", Some(lan)), ("loopback", LOCAL), ("auto", None)] {
        for serving in [true, false] {
            let mut times = Vec::new();
            for _ in 0..10 {
                let start = Instant::now();
                let ep = bind(ip, serving).await?;
                times.push(start.elapsed().as_secs_f64() * 1000.0);
                if serving {
                    endpoint::addresses(&ep, ip)?;
                }
                ep.close().await;
            }
            times.sort_by(f64::total_cmp);
            let median = (times[4] + times[5]) / 2.0;
            println!(
                "{mode} serving={serving} median_ms={median:.3} max_ms={:.3}",
                times[9]
            );
            ensure!(median <= 100.0, "slow {mode} bind: {median:.3} ms");
        }
    }
    Ok(())
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "standalone component timings on a live Windows host"]
async fn windows_network_diagnostics() -> Result<()> {
    // Independent measurements, not additive phases of one bind.
    macro_rules! measure {
        ($label:literal, $expr:expr) => {{
            let start = Instant::now();
            let value = $expr;
            println!("{} {:?}", $label, start.elapsed());
            value
        }};
    }
    measure!("udp", std::net::UdpSocket::bind("0.0.0.0:0"))?;
    measure!("dns", iroh::dns::DnsResolver::new());
    measure!(
        "route",
        netwatch::interfaces::default_route_interface().await
    );
    measure!("interfaces", netdev::get_interfaces());
    measure!("monitor", netwatch::netmon::Monitor::new().await)?;
    Ok(())
}

#[tokio::test]
async fn wrong_token_then_valid_peer_and_existing_destination() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("send");
    let dest = dir.path().join("收件 file");
    let content = vec![37; 600_000];
    fs::write(&src, &content)?;
    let (tx, rx) = oneshot::channel::<String>();
    let sending = send(
        &src,
        LOCAL,
        |t| {
            tx.send(t.to_owned())
                .map_err(|_| anyhow::anyhow!("receiver stopped"))
        },
        |_, _| {},
    );
    let receiving = async {
        let text = rx.await?;
        let (addr, _) = Ticket::decode(&text)?;
        let wrong = Ticket::new(addr.id, addr.ip_addrs().copied().collect())?.encode()?;
        let error = receive(&wrong, &dest, LOCAL, |_, _| {}).await.unwrap_err();
        assert!(error.to_string().contains("rejected"), "{error:#}");
        assert!(!dest.exists());
        assert!(
            receive(&text, &src, LOCAL, |_, _| {})
                .await
                .unwrap_err()
                .to_string()
                .contains("already exists")
        );
        let report = receive(&text, &dest, LOCAL, |_, _| {}).await?;
        assert_eq!(fs::read(&dest)?, content);
        Ok::<_, anyhow::Error>(report)
    };
    let (a, b) = timeout(Duration::from_secs(60), async {
        tokio::try_join!(sending, receiving)
    })
    .await??;
    assert_eq!((a.route, b.route), (Route::Direct, Route::Direct));
    assert_eq!(a.blake3, b.blake3);
    assert_eq!(a.bytes, content.len() as u64);
    Ok(())
}

#[tokio::test]
async fn no_success_for_forged_confirmation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("source");
    fs::write(&src, b"hello")?;
    let (tx, rx) = oneshot::channel::<String>();
    let sending = send(
        &src,
        LOCAL,
        |t| {
            tx.send(t.to_owned())
                .map_err(|_| anyhow::anyhow!("receiver stopped"))
        },
        |_, _| {},
    );
    let peer = async {
        let (addr, token) = Ticket::decode(&rx.await?)?;
        let client = bind(LOCAL, false).await?;
        let conn = client.connect(addr, ALPN).await?;
        let (mut send, mut recv) = conn.open_bi().await?;
        send.write_all(&token).await?;
        assert_eq!(recv.read_to_end(128).await?.len(), 8 + 5 + 32);
        send.write_all(&[0; 32]).await?;
        send.finish()?;
        conn.closed().await;
        Ok::<_, anyhow::Error>(())
    };
    let (result, peer) = timeout(Duration::from_secs(60), async {
        tokio::join!(sending, peer)
    })
    .await?;
    peer?;
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("invalid save confirmation")
    );
    Ok(())
}
