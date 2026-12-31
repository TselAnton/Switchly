use switchly::security::*;
#[test]
fn proof_bound_to_connection_role_and_identity() {
    let alice = Identity::generate().unwrap();
    let bob = Identity::generate().unwrap();
    let proof = alice.prove(&[2; 32], true, "Дом").unwrap();
    assert_eq!(proof.verify(&[2; 32], true).unwrap(), alice.id());
    assert!(proof.verify(&[3; 32], true).is_err());
    assert!(proof.verify(&[2; 32], false).is_err());
    let mut forged = proof;
    forged.cert = bob.cert;
    assert!(forged.verify(&[2; 32], true).is_err());
}
#[test]
fn protected_restart_and_corruption() {
    let alice = Identity::generate().unwrap();
    let mut saved = protect(&alice).unwrap();
    assert!(!saved.windows(alice.key.len()).any(|s| s == alice.key));
    assert_eq!(unprotect::<Identity>(&saved).unwrap().id(), alice.id());
    let i = saved.len() / 2;
    saved[i] ^= 1;
    assert!(unprotect::<Identity>(&saved).is_err());
}
#[test]
fn two_approvals_or_existing_mutual_trust() {
    for a in [false, true] {
        for b in [false, true] {
            assert_eq!(approved(a, b, None, None), a && b);
            assert!(!approved(false, false, Some(true), None));
            assert!(!approved(a, false, Some(true), Some(false)));
            assert!(approved(a, b, Some(true), Some(true)));
        }
    }
}

#[tokio::test]
async fn handshake_matrix() -> anyhow::Result<()> {
    use std::time::Duration;
    use switchly::{pair::*, transport::*};
    let h = Identity::generate()?;
    let c = Identity::generate()?;
    let addr = "127.0.0.1:0".parse()?;
    let server = server(addr, &h.cert, &h.key)?;
    let client = client(addr, &h.cert)?;
    for (index, (known, yes, no, success)) in [
        (false, true, true, true),
        (false, false, true, false),
        (false, true, false, false),
        (true, false, false, true),
        (true, false, false, false),
        (false, true, true, false),
    ]
    .into_iter()
    .enumerate()
    {
        let checked = std::sync::atomic::AtomicUsize::new(0);
        let trust = |_: &str| {
            known && (index != 4 || checked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 2)
        };
        let (a, b) = tokio::join!(client.connect(server.local_addr()?, NAME)?, async {
            server.accept().await.unwrap().await
        });
        let (a, b) = (a?, b?);
        let mut codes = vec![];
        let mut other = vec![];
        let ca = Side {
            me: &c,
            name: "Client",
            expected: Some(&h.id()),
            trusted: &trust,
        };
        let cb = Side {
            me: &h,
            name: "Host",
            expected: None,
            trusted: &trust,
        };
        let (x, y) = tokio::time::timeout(Duration::from_secs(4), async {
            tokio::join!(
                authenticate_for(Duration::from_millis(250), &a, ca, |_, code| {
                    codes.push(code);
                    async move {
                        if index == 5 {
                            std::future::pending::<()>().await
                        }
                        yes
                    }
                }),
                authenticate_for(Duration::from_millis(250), &b, cb, |_, code| {
                    other.push(code);
                    async move {
                        if index == 5 {
                            std::future::pending::<()>().await
                        }
                        no
                    }
                })
            )
        })
        .await?;
        assert_eq!((x.is_ok(), y.is_ok()), (success, success));
        if let (Ok(client), Ok(host)) = (x, y) {
            assert_eq!(client.display_session, host.display_session);
        }
        assert_eq!(codes, other);
        assert_eq!(codes.is_empty(), known);
    }
    Ok(())
}

#[tokio::test]
async fn invalid_framing_and_version_do_not_poison_reconnect() -> anyhow::Result<()> {
    use switchly::{pair::*, transport::*};
    let h = Identity::generate()?;
    let c = Identity::generate()?;
    let addr = "127.0.0.1:0".parse()?;
    let server = server(addr, &h.cert, &h.key)?;
    let client = client(addr, &h.cert)?;
    let (a, b) = tokio::join!(client.connect(server.local_addr()?, NAME)?, async {
        server.accept().await.unwrap().await
    });
    let (a, b) = (a?, b?);
    for version in [1, 2] {
        let (mut tx, _rx) = a.open_bi().await?;
        write(
            &mut tx,
            &(version, c.prove(&binding(&a)?, false, "Client")?),
        )
        .await?;
        let side = Side {
            me: &h,
            name: "Host",
            expected: None,
            trusted: &|_| true,
        };
        let err = authenticate_for(std::time::Duration::from_secs(1), &b, side, |_, _| async {
            true
        })
        .await
        .err()
        .unwrap();
        assert!(err.to_string().contains("версия"), "{err}");
        assert!(err.to_string().contains("Обновите"), "{err}");
    }
    for n in [65536u32, 65537, 5] {
        let mut s = a.open_uni().await?;
        s.write_all(&n.to_be_bytes()).await?;
        s.write_all(b"1").await?;
        if n > 5 {
            s.write_all(&vec![b' '; n as usize - 1]).await?;
        }
        s.finish()?;
        let result = read::<u8>(&mut b.accept_uni().await?).await;
        if n == 65536 {
            assert_eq!(result?, 1)
        } else {
            assert!(result.is_err())
        }
    }
    let (a, b) = tokio::join!(client.connect(server.local_addr()?, NAME)?, async {
        server.accept().await.unwrap().await
    });
    let (a, b) = (a?, b?);
    write(&mut a.open_uni().await?, &42).await?;
    assert_eq!(read::<u8>(&mut b.accept_uni().await?).await?, 42);
    Ok(())
}
