//! The Workload Authorization Grant fields on Applications, their IdPs and
//! Connectors decode when present, default to `None` when an older server
//! omits them, and are left out of a request body when unset.

use std::collections::BTreeMap;

use introspection_sdk::{
    Application, ApplicationIdp, ApplicationIdpCreateParams, ApplicationIdpGrantProfile,
    ApplicationUpdateParams, AssertionProfile, Connector, ConnectorAuthMode, ConnectorCreateParams,
};
use serde_json::{json, Value};

const ID: &str = "019fc000-0000-7000-8000-000000000001";
const ORG: &str = "019fc000-0000-7000-8000-000000000002";
const PROJECT: &str = "019fc000-0000-7000-8000-000000000003";
const MEMBER: &str = "019fc000-0000-7000-8000-000000000004";
const NOW: &str = "2026-12-10T00:00:00Z";

fn application() -> Value {
    json!({
        "id": ID, "org_id": ORG, "project_id": PROJECT, "created_at": NOW, "updated_at": NOW,
        "name": "agents", "application_type": "jwks", "environment": "production",
        "client_id": "app_123", "created_by_member_id": MEMBER,
    })
}

fn application_idp() -> Value {
    json!({
        "id": ID, "org_id": ORG, "application_id": ID, "created_at": NOW, "updated_at": NOW,
        "idp_provider": "generic", "issuer": "https://idp.example.com", "client_id": "c",
        "status": "active", "is_active": true,
    })
}

fn connector() -> Value {
    json!({
        "id": ID, "org_id": ORG, "project_id": PROJECT, "created_at": NOW, "updated_at": NOW,
        "slug": "crm", "name": "CRM", "provider": "generic", "auth_mode": "workload_grant",
        "environment": "production", "status": "active",
    })
}

#[test]
fn the_workload_grant_fields_decode_and_round_trip() {
    let mut app = application();
    app["assertion_profile"] = json!("typed");
    let app: Application = serde_json::from_value(app).unwrap();
    assert_eq!(app.assertion_profile, Some(AssertionProfile::Typed));
    assert_eq!(
        serde_json::to_value(&app).unwrap()["assertion_profile"],
        json!("typed")
    );

    let mut idp = application_idp();
    idp["grant_profile"] = json!("wag");
    idp["tenant_claim"] = json!("org_id");
    idp["tenant_value"] = json!("acme");
    idp["required_claims"] = json!({"aud": "introspection"});
    let idp: ApplicationIdp = serde_json::from_value(idp).unwrap();
    assert_eq!(idp.grant_profile, Some(ApplicationIdpGrantProfile::Wag));
    assert_eq!(idp.tenant_claim.as_deref(), Some("org_id"));
    assert_eq!(idp.tenant_value.as_deref(), Some("acme"));
    assert_eq!(
        idp.required_claims,
        Some(BTreeMap::from([("aud".into(), "introspection".into())]))
    );

    let mut conn = connector();
    conn["assertion_algorithm"] = json!("ML-DSA-65");
    let conn: Connector = serde_json::from_value(conn).unwrap();
    assert_eq!(conn.auth_mode, ConnectorAuthMode::WorkloadGrant);
    assert_eq!(conn.assertion_algorithm.as_deref(), Some("ML-DSA-65"));
    let wire = serde_json::to_value(&conn).unwrap();
    assert_eq!(wire["auth_mode"], json!("workload_grant"));
    assert_eq!(wire["assertion_algorithm"], json!("ML-DSA-65"));
}

#[test]
fn an_older_server_without_the_fields_still_decodes() {
    let app: Application = serde_json::from_value(application()).unwrap();
    assert_eq!(app.assertion_profile, None);

    let idp: ApplicationIdp = serde_json::from_value(application_idp()).unwrap();
    assert_eq!(idp.grant_profile, None);
    assert_eq!(idp.tenant_claim, None);
    assert_eq!(idp.tenant_value, None);
    assert_eq!(idp.required_claims, None);

    let mut conn = connector();
    conn["auth_mode"] = json!("static");
    let conn: Connector = serde_json::from_value(conn).unwrap();
    assert_eq!(conn.auth_mode, ConnectorAuthMode::Static);
    assert_eq!(conn.assertion_algorithm, None);
}

#[test]
fn a_profile_this_build_predates_is_kept() {
    let mut app = application();
    app["assertion_profile"] = json!("strict");
    let app: Application = serde_json::from_value(app).unwrap();
    assert_eq!(
        app.assertion_profile,
        Some(AssertionProfile::Unknown(json!("strict")))
    );

    let mut idp = application_idp();
    idp["grant_profile"] = json!("txn");
    let idp: ApplicationIdp = serde_json::from_value(idp).unwrap();
    assert_eq!(
        idp.grant_profile,
        Some(ApplicationIdpGrantProfile::Unknown(json!("txn")))
    );
}

#[test]
fn request_bodies_carry_the_fields_only_when_set() {
    assert_eq!(
        serde_json::to_value(ApplicationUpdateParams {
            assertion_profile: Some(AssertionProfile::Typed),
            ..Default::default()
        })
        .unwrap(),
        json!({"assertion_profile": "typed"})
    );
    assert_eq!(
        serde_json::to_value(ApplicationUpdateParams::default()).unwrap(),
        json!({})
    );

    assert_eq!(
        serde_json::to_value(ApplicationIdpCreateParams {
            grant_profile: Some(ApplicationIdpGrantProfile::Wag),
            tenant_claim: Some("org_id".into()),
            tenant_value: Some("acme".into()),
            required_claims: Some(BTreeMap::from([("aud".into(), "introspection".into())])),
            audience_client_id: Some("aud_client".into()),
            ..Default::default()
        })
        .unwrap(),
        json!({
            "grant_profile": "wag",
            "tenant_claim": "org_id",
            "tenant_value": "acme",
            "required_claims": {"aud": "introspection"},
            "audience_client_id": "aud_client",
        })
    );
    assert_eq!(
        serde_json::to_value(ApplicationIdpCreateParams::default()).unwrap(),
        json!({})
    );

    let create = ConnectorCreateParams {
        assertion_audience: Some("https://as.example.com".into()),
        assertion_algorithm: Some("ES256".into()),
        ..ConnectorCreateParams::new("CRM", "generic", ConnectorAuthMode::WorkloadGrant)
    };
    assert_eq!(
        serde_json::to_value(&create).unwrap(),
        json!({
            "name": "CRM",
            "provider": "generic",
            "auth_mode": "workload_grant",
            "assertion_audience": "https://as.example.com",
            "assertion_algorithm": "ES256",
        })
    );
}
