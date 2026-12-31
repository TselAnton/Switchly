use base64::{Engine, engine::general_purpose::STANDARD};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use switchly::update::*;
#[test]
fn signed_metadata_does_not_download_without_consent() {
    let bytes = b"test";
    let key = Ed25519KeyPair::from_pkcs8(
        Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .unwrap()
            .as_ref(),
    )
    .unwrap();
    let hash = switchly::discovery::fingerprint(bytes);
    let next = format!(
        "{}.0.0",
        env!("CARGO_PKG_VERSION_MAJOR").parse::<u64>().unwrap() + 1
    );
    let tag = format!("v{next}");
    let msg = format!("Switchly-win-x64 {next} {hash}");
    let signature = STANDARD.encode(key.sign(msg.as_bytes()));
    let body = format!("{msg} {signature}");
    let public = key.public_key().as_ref();
    let offer = Offer::verify(&tag, &body, public).unwrap();
    assert!(Offer::verify("v0.3.0", &body, public).is_err());
    assert!(Offer::verify(&tag, &body, &[0; 32]).is_err());
    assert!(Offer::verify(&tag, &body.replace(&next, "0.1.0"), public).is_err());
    assert!(
        offer
            .fetch(false, || panic!("no request"))
            .unwrap()
            .is_none()
    );
    assert!(offer.fetch(true, || Ok(vec![1])).is_err());
    assert!(offer.fetch(true, || anyhow::bail!("offline")).is_err());
    assert_eq!(
        offer.fetch(true, || Ok(bytes.to_vec())).unwrap().unwrap(),
        bytes
    );
}
