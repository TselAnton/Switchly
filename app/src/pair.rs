use crate::security::*;
use anyhow::{Result, ensure};
use quinn::{Connection, RecvStream, SendStream};
use serde::{Serialize, de::DeserializeOwned};
use tokio::time::{Duration, timeout};

pub async fn write<T: Serialize>(s: &mut SendStream, item: &T) -> Result<()> {
    let bytes = serde_json::to_vec(item)?;
    ensure!(bytes.len() <= 65536);
    s.write_all(&(bytes.len() as u32).to_be_bytes()).await?;
    s.write_all(&bytes).await?;
    Ok(())
}
pub async fn read<T: DeserializeOwned>(s: &mut RecvStream) -> Result<T> {
    let mut prefix = [0; 4];
    s.read_exact(&mut prefix).await?;
    let len = u32::from_be_bytes(prefix) as usize;
    ensure!(len <= 65536);
    let mut bytes = vec![0; len];
    s.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}
pub struct Side<'a> {
    pub me: &'a Identity,
    pub name: &'a str,
    pub expected: Option<&'a str>,
    pub trusted: &'a (dyn Fn(&str) -> bool + Sync),
}
pub struct Session {
    pub display_session: [u8; 16],
    pub id: String,
    pub name: String,
    pub send: SendStream,
    pub recv: RecvStream,
}
const VERSION: u16 = 2;
pub async fn authenticate_for<F: Future<Output = bool>>(
    deadline: Duration,
    conn: &Connection,
    side: Side<'_>,
    ask: impl FnOnce(String, String) -> F,
) -> Result<Session> {
    let host = side.expected.is_none();
    let b = binding(conn)?;
    let me = side.me.id();
    let (mut send, mut recv, proof, peer, known, remote) = timeout(Duration::from_secs(6), async {
        let (mut send, mut recv) = if host {
            conn.accept_bi().await?
        } else {
            conn.open_bi().await?
        };
        write(&mut send, &(VERSION, side.me.prove(&b, host, side.name)?)).await?;
        let (v, proof): (u16, Proof) = read(&mut recv).await?;
        ensure!(
            v == VERSION,
            "Несовместимая версия протокола. Обновите Switchly на обоих ПК"
        );
        let peer = proof.verify(&b, !host)?;
        ensure!(
            peer != me && side.expected.is_none_or(|pin| pin == peer),
            "Устройство изменилось"
        );
        let known = (side.trusted)(&peer);
        write(&mut send, &known).await?;
        let remote: bool = read(&mut recv).await?;
        Ok::<_, anyhow::Error>((send, recv, proof, peer, known, remote))
    })
    .await??;
    if !approved(known, remote, None, None) {
        let code = if host {
            code(&b, &me, &peer)
        } else {
            code(&b, &peer, &me)
        };
        let wait = async {
            let local = ask(proof.name.clone(), code);
            let remote_vote = read::<bool>(&mut recv);
            tokio::pin!(local, remote_vote);
            let (yes, other) = tokio::select! {
            yes=&mut local=>{write(&mut send,&yes).await?;ensure!(yes,"Отклонено");(yes,remote_vote.await?)},
            vote=&mut remote_vote=>{ensure!(vote?,"Отклонено");let yes=local.await;write(&mut send,&yes).await?;(yes,true)}
            };
            ensure!(
                approved(known, remote, Some(yes), Some(other)),
                "Отказ в сопряжении"
            );
            Ok::<_, anyhow::Error>(())
        };
        tokio::select! {
        r=timeout(deadline,wait)=>r??,
        _=conn.closed()=>anyhow::bail!("Сопряжение прервано")
        }
    }
    if known {
        ensure!((side.trusted)(&peer), "Доверие отозвано");
    }
    // Separate public session label, independent of pairing proofs and verification codes.
    let mut display_session = [0; 16];
    conn.export_keying_material(
        &mut display_session,
        b"EXPORTER-Switchly-Display-Session",
        b"",
    )
    .map_err(|_| anyhow::anyhow!("Не удалось определить сеанс дисплеев"))?;
    Ok(Session {
        display_session,
        id: peer,
        name: proof.name,
        send,
        recv,
    })
}
