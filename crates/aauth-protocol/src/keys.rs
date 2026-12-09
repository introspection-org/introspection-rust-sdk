//! The keys this crate signs with, Ed25519 or, with the `ml-dsa` feature,
//! ML-DSA-65: an agent's session key, which its agent token's `cnf.jwk` binds,
//! and a server's token-signing key.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ed25519_dalek::pkcs8::{DecodePrivateKey, EncodePrivateKey};
use ed25519_dalek::Signer;

use crate::error::{Error, Result};
use crate::jwk::{Algorithm, Jwk, Jwks};

/// A private key, with its public JWK and thumbprint.
///
/// ```
/// use aauth_protocol::SigningKey;
///
/// let key = SigningKey::generate();
/// let again = SigningKey::from_pkcs8_pem(&key.to_pkcs8_pem()?)?;
/// assert_eq!(key.thumbprint(), again.thumbprint());
/// # Ok::<(), aauth_protocol::Error>(())
/// ```
pub struct SigningKey {
    key: Secret,
    jwk: Jwk,
    thumbprint: String,
}

enum Secret {
    Ed25519(ed25519_dalek::SigningKey),
    #[cfg(feature = "ml-dsa")]
    MlDsa65(aws_lc_rs::signature::PqdsaKeyPair),
}

impl std::fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SigningKey")
            .field("thumbprint", &self.thumbprint)
            .finish_non_exhaustive()
    }
}

impl SigningKey {
    /// A fresh Ed25519 key from the operating system's randomness.
    pub fn generate() -> Self {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).expect("the operating system provides randomness");
        Self::from_bytes(&seed)
    }

    /// The Ed25519 key a 32-byte seed derives.
    pub fn from_bytes(seed: &[u8; 32]) -> Self {
        Self::new(Secret::Ed25519(ed25519_dalek::SigningKey::from_bytes(seed)))
    }

    /// A fresh ML-DSA-65 key from the operating system's randomness.
    #[cfg(feature = "ml-dsa")]
    pub fn generate_ml_dsa_65() -> Self {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).expect("the operating system provides randomness");
        Self::ml_dsa_65_from_seed(&seed)
    }

    /// The ML-DSA-65 key a 32-byte FIPS 204 seed (ξ) derives.
    #[cfg(feature = "ml-dsa")]
    pub fn ml_dsa_65_from_seed(seed: &[u8; 32]) -> Self {
        use aws_lc_rs::signature::{PqdsaKeyPair, ML_DSA_65_SIGNING};
        let key = PqdsaKeyPair::from_seed(&ML_DSA_65_SIGNING, seed)
            .expect("a 32-byte seed is an ML-DSA-65 key");
        Self::new(Secret::MlDsa65(key))
    }

    /// A PKCS#8 PEM (`-----BEGIN PRIVATE KEY-----`): Ed25519, or ML-DSA-65
    /// with the `ml-dsa` feature.
    pub fn from_pkcs8_pem(pem: &str) -> Result<Self> {
        let ed25519 = ed25519_dalek::SigningKey::from_pkcs8_pem(pem);
        #[cfg(feature = "ml-dsa")]
        if ed25519.is_err() {
            use aws_lc_rs::signature::{PqdsaKeyPair, ML_DSA_65_SIGNING};
            let der = pem_der(pem)?;
            return PqdsaKeyPair::from_pkcs8(&ML_DSA_65_SIGNING, &der)
                .map(|key| Self::new(Secret::MlDsa65(key)))
                .map_err(|e| Error::Key(e.to_string()));
        }
        ed25519
            .map(|key| Self::new(Secret::Ed25519(key)))
            .map_err(|e| Error::Key(e.to_string()))
    }

    /// The key as a PKCS#8 PEM. It is secret: store it like a password.
    pub fn to_pkcs8_pem(&self) -> Result<String> {
        match &self.key {
            Secret::Ed25519(key) => key
                .to_pkcs8_pem(Default::default())
                .map(|pem| pem.to_string())
                .map_err(|e| Error::Key(e.to_string())),
            #[cfg(feature = "ml-dsa")]
            Secret::MlDsa65(key) => {
                use base64::engine::general_purpose::STANDARD;
                let der = key.to_pkcs8v1().map_err(|e| Error::Key(e.to_string()))?;
                let body = STANDARD.encode(der.as_ref());
                let lines: Vec<&str> = body
                    .as_bytes()
                    .chunks(64)
                    .map(|line| std::str::from_utf8(line).expect("base64 is ASCII"))
                    .collect();
                Ok(format!(
                    "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
                    lines.join("\n")
                ))
            }
        }
    }

    fn new(key: Secret) -> Self {
        let jwk = match &key {
            Secret::Ed25519(key) => Jwk {
                kty: "OKP".into(),
                crv: Some("Ed25519".into()),
                x: Some(URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes())),
                alg: Some(Algorithm::Ed25519.as_str().into()),
                ..Default::default()
            },
            #[cfg(feature = "ml-dsa")]
            Secret::MlDsa65(key) => {
                use aws_lc_rs::signature::KeyPair;
                Jwk {
                    kty: "AKP".into(),
                    pub_: Some(URL_SAFE_NO_PAD.encode(key.public_key().as_ref())),
                    alg: Some(Algorithm::MlDsa65.as_str().into()),
                    ..Default::default()
                }
            }
        };
        let thumbprint = jwk
            .thumbprint()
            .expect("an OKP or AKP JWK has a thumbprint");
        Self {
            key,
            jwk,
            thumbprint,
        }
    }

    /// RFC 7638 thumbprint of the public key.
    pub fn thumbprint(&self) -> &str {
        &self.thumbprint
    }

    /// The algorithm it signs with.
    pub fn algorithm(&self) -> Algorithm {
        match &self.key {
            Secret::Ed25519(_) => Algorithm::Ed25519,
            #[cfg(feature = "ml-dsa")]
            Secret::MlDsa65(_) => Algorithm::MlDsa65,
        }
    }

    /// The public key, with `alg`, as a `cnf.jwk` carries it.
    pub fn public_jwk(&self) -> Jwk {
        self.jwk.clone()
    }

    /// The public key as a one-key JWKS, its `kid` the thumbprint.
    pub fn jwks(&self) -> Jwks {
        Jwks {
            keys: vec![Jwk {
                kid: Some(self.thumbprint.clone()),
                use_: Some("sig".into()),
                ..self.jwk.clone()
            }],
        }
    }

    /// Sign `message`: a 64-byte Ed25519 signature, or a 3309-byte ML-DSA-65
    /// one, which is randomized, so it differs on every call.
    pub fn sign(&self, message: &[u8]) -> Vec<u8> {
        match &self.key {
            Secret::Ed25519(key) => key.sign(message).to_bytes().to_vec(),
            #[cfg(feature = "ml-dsa")]
            Secret::MlDsa65(key) => {
                let mut signature = vec![0u8; key.algorithm().signature_len()];
                key.sign(message, &mut signature)
                    .expect("the buffer is the signature's length");
                signature
            }
        }
    }
}

/// The DER inside a PEM's base64 lines.
#[cfg(feature = "ml-dsa")]
fn pem_der(pem: &str) -> Result<Vec<u8>> {
    use base64::engine::general_purpose::STANDARD;
    let body: String = pem
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("-----"))
        .collect();
    STANDARD
        .decode(body)
        .map_err(|_| Error::Key("the PEM is not base64".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pem_round_trips() {
        let key = SigningKey::generate();
        let again = SigningKey::from_pkcs8_pem(&key.to_pkcs8_pem().unwrap()).unwrap();
        assert_eq!(key.thumbprint(), again.thumbprint());
    }

    #[cfg(feature = "ml-dsa")]
    #[test]
    fn an_ml_dsa_65_key_round_trips_and_its_signature_verifies() {
        let key = SigningKey::generate_ml_dsa_65();
        let again = SigningKey::from_pkcs8_pem(&key.to_pkcs8_pem().unwrap()).unwrap();
        assert_eq!(key.thumbprint(), again.thumbprint());
        assert_eq!(key.algorithm(), Algorithm::MlDsa65);
        assert_eq!(key.public_jwk().algorithm(), Ok(Algorithm::MlDsa65));

        let signature = key.sign(b"hello");
        assert_eq!(signature.len(), 3309);
        let jwk = again.public_jwk();
        assert!(jwk.verify(Algorithm::MlDsa65, b"hello", &signature));
        assert!(!jwk.verify(Algorithm::MlDsa65, b"hellO", &signature));
        assert!(!jwk.verify(Algorithm::MlDsa65, b"hello", &signature[1..]));
    }

    #[test]
    fn a_signature_verifies_under_the_public_jwk() {
        let key = SigningKey::generate();
        let signature = key.sign(b"hello");
        assert!(key
            .public_jwk()
            .verify(Algorithm::Ed25519, b"hello", &signature));
        assert!(!key
            .public_jwk()
            .verify(Algorithm::Ed25519, b"hellO", &signature));
    }
}
