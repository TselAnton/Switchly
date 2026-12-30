use quinn::{ClientConfig, Endpoint, ServerConfig, TransportConfig};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use std::{net::SocketAddr, sync::Arc, time::Duration};
pub const NAME: &str = "switchly.local";
fn config() -> Arc<TransportConfig> {
    let mut c = TransportConfig::default();
    c.keep_alive_interval(Some(Duration::from_millis(300)));
    c.max_idle_timeout(Some(Duration::from_secs(3).try_into().unwrap()));
    c.max_concurrent_bidi_streams(4u32.into())
        .max_concurrent_uni_streams(4u32.into());
    Arc::new(c)
}
pub fn server(addr: SocketAddr, cert: &[u8], key: &[u8]) -> anyhow::Result<Endpoint> {
    let mut cfg = ServerConfig::with_single_cert(
        vec![CertificateDer::from(cert.to_vec())],
        PrivatePkcs8KeyDer::from(key.to_vec()).into(),
    )?;
    cfg.transport_config(config());
    Ok(Endpoint::server(cfg, addr)?)
}
pub fn client(addr: SocketAddr, cert: &[u8]) -> anyhow::Result<Endpoint> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(cert.to_vec()))?;
    let mut cfg = ClientConfig::with_root_certificates(Arc::new(roots))?;
    cfg.transport_config(config());
    let mut ep = Endpoint::client(addr)?;
    ep.set_default_client_config(cfg);
    Ok(ep)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn quic_loopback() -> anyhow::Result<()> {
        let rcgen::CertifiedKey { cert, signing_key } =
            rcgen::generate_simple_self_signed(vec![NAME.into()])?;
        let addr = "127.0.0.1:0".parse()?;
        let s = server(addr, cert.der(), &signing_key.serialize_der())?;
        let c = client(addr, cert.der())?;
        let a = c.connect(s.local_addr()?, NAME)?;
        let (left, right) = tokio::join!(a, async { s.accept().await.unwrap().await });
        let (left, right) = (left?, right?);
        left.open_uni().await?.write_all(b"test").await?;
        assert_eq!(right.accept_uni().await?.read_to_end(4).await?, b"test");
        Ok(())
    }
}
