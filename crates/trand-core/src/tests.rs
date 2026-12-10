use super::*;
use std::{fs, net::Ipv4Addr};
use tokio::sync::oneshot;

const LOCAL: Option<IpAddr> = Some(IpAddr::V4(Ipv4Addr::LOCALHOST));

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
