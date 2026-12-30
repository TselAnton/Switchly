use crate::discovery::{fingerprint, valid_name};
use anyhow::{Result, anyhow, ensure};
use ring::{rand::SystemRandom, signature as sig};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

fn dpapi(input: &[u8], seal: bool) -> Result<Vec<u8>> {
    let blob = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into()?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // DPAPI borrows the input for this call and allocates the result with LocalAlloc.
    unsafe {
        let ok = if seal {
            CryptProtectData(
                &blob,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &blob,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        ensure!(!output.pbData.is_null());
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(bytes)
    }
}
pub fn protect<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    dpapi(&serde_json::to_vec(value)?, true)
}
pub fn unprotect<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    Ok(serde_json::from_slice(&dpapi(bytes, false)?)?)
}

#[derive(Serialize, Deserialize)]
pub struct Identity {
    pub cert: Vec<u8>,
    pub key: Vec<u8>,
}
#[derive(Serialize, Deserialize)]
pub struct Proof {
    pub cert: Vec<u8>,
    pub name: String,
    signature: Vec<u8>,
}
fn signed(binding: &[u8; 32], host: bool, name: &str, cert: &[u8]) -> Vec<u8> {
    [
        b"Switchly proof v1".as_slice(),
        binding,
        &[host as u8],
        fingerprint(cert).as_bytes(),
        name.as_bytes(),
    ]
    .concat()
}
impl Identity {
    pub fn generate() -> Result<Self> {
        let signing_key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
        let cert = rcgen::CertificateParams::new(vec![crate::transport::NAME.into()])?
            .self_signed(&signing_key)?;
        Ok(Self {
            cert: cert.der().to_vec(),
            key: signing_key.serialize_der(),
        })
    }
    pub fn id(&self) -> String {
        fingerprint(&self.cert)
    }
    pub fn prove(&self, binding: &[u8; 32], host: bool, name: &str) -> Result<Proof> {
        let rng = SystemRandom::new();
        let key =
            sig::EcdsaKeyPair::from_pkcs8(&sig::ECDSA_P256_SHA256_ASN1_SIGNING, &self.key, &rng)
                .map_err(|_| anyhow!("Ключ недоступен"))?;
        let signature = key
            .sign(&rng, &signed(binding, host, name, &self.cert))
            .map_err(|_| anyhow!("Ошибка подписи"))?;
        Ok(Proof {
            cert: self.cert.clone(),
            name: name.into(),
            signature: signature.as_ref().into(),
        })
    }
}
impl Proof {
    pub fn verify(&self, binding: &[u8; 32], host: bool) -> Result<String> {
        ensure!(valid_name(&self.name) && self.cert.len() <= 2048);
        let (remaining, cert) = x509_parser::parse_x509_certificate(&self.cert)
            .map_err(|_| anyhow!("Некорректный сертификат"))?;
        ensure!(remaining.is_empty() && cert.validity().is_valid());
        let public = sig::UnparsedPublicKey::new(
            &sig::ECDSA_P256_SHA256_ASN1,
            &cert.public_key().subject_public_key.data,
        );
        public
            .verify(
                &signed(binding, host, &self.name, &self.cert),
                &self.signature,
            )
            .map_err(|_| anyhow!("Подпись отклонена"))?;
        Ok(fingerprint(&self.cert))
    }
}
pub fn binding(conn: &quinn::Connection) -> Result<[u8; 32]> {
    let mut b = [0; 32];
    conn.export_keying_material(&mut b, b"EXPORTER-Channel-Binding", b"")
        .map_err(|_| anyhow!("TLS exporter"))?;
    Ok(b)
}
pub fn code(b: &[u8; 32], host: &str, client: &str) -> String {
    let h = fingerprint(
        &[
            b"Switchly compare v1".as_slice(),
            b,
            host.as_bytes(),
            client.as_bytes(),
        ]
        .concat(),
    );
    format!("{} {} {}", &h[..4], &h[4..8], &h[8..12]).to_uppercase()
}
pub fn approved(
    known_here: bool,
    known_there: bool,
    here: Option<bool>,
    there: Option<bool>,
) -> bool {
    (known_here && known_there && here.is_none() && there.is_none())
        || (here == Some(true) && there == Some(true))
}
