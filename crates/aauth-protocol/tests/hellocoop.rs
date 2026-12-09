//! Agreement with `@hellocoop/httpsig`, by the spec's author, on fixed
//! requests (`vectors/hellocoop.json`): what it signed verifies here, and what
//! this crate signs is what it verified. The top-level cases use an Ed25519
//! key and are exact; `ml_dsa_65` repeats them with an ML-DSA-65 key, whose
//! signatures are randomized, so only its other headers are compared.

use aauth_protocol::discovery::NoKeys;
use aauth_protocol::httpsig::{sign_jwt, verify, Incoming, Outgoing, Verified, VerifyOptions};
use aauth_protocol::jwk::Algorithm;
use aauth_protocol::{SignatureError, SigningKey};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use http::{HeaderMap, HeaderName, HeaderValue};
use serde_json::{Map, Value};

fn vectors() -> Value {
    serde_json::from_str(include_str!("vectors/hellocoop.json")).unwrap()
}

/// The vector set an algorithm's cases live in.
fn set(vectors: &Value, algorithm: Algorithm) -> &Value {
    match algorithm {
        Algorithm::Ed25519 => vectors,
        Algorithm::MlDsa65 => &vectors["ml_dsa_65"],
        other => panic!("no vectors for {other:?}"),
    }
}

fn seed(set: &Value) -> [u8; 32] {
    URL_SAFE_NO_PAD
        .decode(set["seed"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap()
}

fn key(vectors: &Value, algorithm: Algorithm) -> SigningKey {
    let seed = seed(set(vectors, algorithm));
    match algorithm {
        Algorithm::Ed25519 => SigningKey::from_bytes(&seed),
        #[cfg(feature = "ml-dsa")]
        Algorithm::MlDsa65 => SigningKey::ml_dsa_65_from_seed(&seed),
        other => panic!("no key for {other:?}"),
    }
}

fn headers(case: &Value) -> &Map<String, Value> {
    case["headers"].as_object().unwrap()
}

fn cases<'a>(set: &'a Value, name: &str) -> &'a Vec<Value> {
    set[name].as_array().unwrap()
}

fn sign_case(vectors: &Value, algorithm: Algorithm, case: &Value) -> Map<String, Value> {
    sign_jwt(
        &key(vectors, algorithm),
        set(vectors, algorithm)["jwt"].as_str().unwrap(),
        &Outgoing {
            method: case["method"].as_str().unwrap(),
            url: case["url"].as_str().unwrap(),
            content_type: case["content_type"].as_str(),
            body: case["body"].as_str().map(str::as_bytes),
            created: vectors["created"].as_i64().unwrap(),
        },
    )
    .unwrap()
    .into_iter()
    .map(|(k, v)| (k, Value::String(v)))
    .collect()
}

async fn verify_case(
    vectors: &Value,
    case: &Value,
    headers: &Map<String, Value>,
) -> Result<Verified, SignatureError> {
    let url = url::Url::parse(case["url"].as_str().unwrap()).unwrap();
    let mut map = HeaderMap::new();
    for (name, value) in headers {
        map.insert(
            HeaderName::from_bytes(name.as_bytes()).unwrap(),
            HeaderValue::from_str(value.as_str().unwrap()).unwrap(),
        );
    }
    verify(
        &Incoming {
            method: case["method"].as_str().unwrap(),
            authority: url.host_str().unwrap(),
            path: url.path(),
            query: url.query(),
            headers: &map,
            body: case["body"].as_str().map(str::as_bytes),
        },
        &VerifyOptions {
            now: vectors["created"].as_i64().unwrap(),
            require_content_digest: true,
            ..Default::default()
        },
        &NoKeys,
    )
    .await
}

#[test]
fn requests_signed_here_are_the_ones_hellocoop_verified() {
    let vectors = vectors();
    for case in cases(&vectors, "signed_here_verified_by_hellocoop") {
        let signed = sign_case(&vectors, Algorithm::Ed25519, case);
        assert_eq!(&signed, headers(case), "{} {}", case["method"], case["url"]);
    }
}

#[cfg(feature = "ml-dsa")]
#[tokio::test]
async fn what_this_crate_signs_with_ml_dsa_65_is_what_hellocoop_verified() {
    let vectors = vectors();
    let set = set(&vectors, Algorithm::MlDsa65);
    let thumbprint = key(&vectors, Algorithm::MlDsa65).thumbprint().to_string();
    for case in cases(set, "signed_here_verified_by_hellocoop") {
        let signed = sign_case(&vectors, Algorithm::MlDsa65, case);
        let without_signature = |h: &Map<String, Value>| {
            let mut h = h.clone();
            h.remove("signature");
            h
        };
        assert_eq!(
            without_signature(&signed),
            without_signature(headers(case)),
            "{} {}",
            case["method"],
            case["url"]
        );
        for headers in [&signed, headers(case)] {
            let verified = verify_case(&vectors, case, headers)
                .await
                .unwrap_or_else(|e| panic!("{} {}: {e}", case["method"], case["url"]));
            assert_eq!(verified.thumbprint, thumbprint);
        }
    }
}

#[tokio::test]
async fn requests_hellocoop_signed_verify_here() {
    let vectors = vectors();
    for algorithm in [
        Algorithm::Ed25519,
        #[cfg(feature = "ml-dsa")]
        Algorithm::MlDsa65,
    ] {
        let thumbprint = key(&vectors, algorithm).thumbprint().to_string();
        for case in cases(set(&vectors, algorithm), "signed_by_hellocoop") {
            let verified = verify_case(&vectors, case, headers(case))
                .await
                .unwrap_or_else(|e| {
                    panic!("{algorithm:?} {} {}: {e}", case["method"], case["url"])
                });
            assert_eq!(verified.thumbprint, thumbprint);
        }
    }
}

#[cfg(feature = "ml-dsa")]
#[tokio::test]
async fn a_tampered_ml_dsa_65_request_does_not_verify() {
    let vectors = vectors();
    let set = set(&vectors, Algorithm::MlDsa65);
    let case = cases(set, "signed_by_hellocoop")
        .iter()
        .find(|case| case["body"].is_string())
        .unwrap();
    let mut tampered = case.clone();
    tampered["body"] = Value::String(r#"{"description":"Sydnei"}"#.into());
    let error = verify_case(&vectors, &tampered, headers(case))
        .await
        .unwrap_err();
    assert_eq!(error.code, "invalid_input", "{error}");

    let mut headers = headers(case).clone();
    let signature = headers["signature"].as_str().unwrap();
    let (label, value) = signature.split_at("sig=:".len());
    let first = if value.starts_with('A') { 'B' } else { 'A' };
    let corrupted = format!("{label}{first}{}", &value[1..]);
    headers.insert("signature".into(), Value::String(corrupted));
    let error = verify_case(&vectors, case, &headers).await.unwrap_err();
    assert_eq!(error.code, "invalid_signature", "{error}");
}
