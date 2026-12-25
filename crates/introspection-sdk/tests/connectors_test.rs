//! Integration tests for the connectors CP surface (`client.connectors`)
//! backed by `wiremock`.
//!
//! Like the other REST tests these construct the namespace directly via
//! [`HttpClient::from_parts`], swapping the real CP for a mock server.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use introspection_sdk::api::{HttpClient, HttpConfig, IntrospectionAPIError};
use introspection_sdk::{
    ClientRegistrationMethod, ConnectionBrokerSubjectType, ConnectionMissionConstraints,
    ConnectionTokenParams, ConnectionTokenResult, ConnectorAppListParams, ConnectorAuthMode,
    ConnectorAuthorizeBinding, ConnectorAuthorizeParams, ConnectorCreateParams,
    ConnectorCustomAppSearchParams, ConnectorListParams, ConnectorOAuthDiscoveryParams,
    ConnectorUpdateParams, Connectors, PaginationParams, RunnerIdentity, StringOrUuid,
    WebhookSecretStatus, WebhookSecretType,
};
use serde_json::json;
use uuid::Uuid;
use wiremock::matchers::{body_json, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn build_http(server: &MockServer) -> Arc<HttpClient> {
    let cfg = HttpConfig {
        api_url: server.uri(),
        token: "intro_test".to_string(),
        additional_headers: HashMap::new(),
        timeout: Duration::from_secs(5),
        max_retries: 2,
        retry_base: Duration::from_millis(1),
    };
    Arc::new(HttpClient::from_parts(reqwest::Client::new(), cfg))
}

const CONNECTOR_ID: &str = "11111111-1111-1111-1111-111111111111";
const CONNECTION_ID: &str = "22222222-2222-2222-2222-222222222222";

fn connector_id() -> Uuid {
    Uuid::parse_str(CONNECTOR_ID).unwrap()
}

fn connection_id() -> Uuid {
    Uuid::parse_str(CONNECTION_ID).unwrap()
}

fn connector_json() -> serde_json::Value {
    json!({
        "id": CONNECTOR_ID,
        "org_id": "00000000-0000-0000-0000-0000000000aa",
        "project_id": "00000000-0000-0000-0000-0000000000bb",
        "created_at": "2026-08-08T00:00:00Z",
        "updated_at": "2026-08-08T00:00:00Z",
        "slug": "slack-support",
        "name": "Slack (support)",
        "provider": "slack",
        "auth_mode": "oauth_stored",
        "environment": "production",
        "scopes": ["chat:write"],
        "api_hosts": ["slack.com"],
        "status": "active",
        "requires_runtime": true,
    })
}

fn page(records: Vec<serde_json::Value>) -> serde_json::Value {
    json!({ "records": records, "count": records.len(), "total_count": records.len(), "next": null })
}

#[tokio::test]
async fn list_uses_authenticated_project_and_parses_records() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/connectors"))
        .and(query_param("limit", "50"))
        .and(query_param_is_missing("next"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![connector_json()])))
        .mount(&server)
        .await;

    let connectors = Connectors::new(build_http(&server));
    let params = ConnectorListParams {
        limit: Some(50),
        ..Default::default()
    };
    let found: Vec<_> = connectors.list(&params).collect().await;

    assert_eq!(found.len(), 1);
    let connector = found[0].as_ref().unwrap();
    assert_eq!(connector.slug, "slack-support");
    // Server-derived: a chat provider must name the agent that replies.
    assert!(connector.requires_runtime);
}

#[tokio::test]
async fn create_posts_the_body_using_authenticated_project_scope() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/connectors"))
        .and(body_json(json!({
            "name": "Slack (support)",
            "provider": "slack",
            "auth_mode": "oauth_stored",
            "scopes": ["chat:write"],
            "client_id": "client-abc",
            "client_secret": "secret-xyz",
        })))
        .respond_with(ResponseTemplate::new(201).set_body_json(connector_json()))
        .mount(&server)
        .await;

    let connectors = Connectors::new(build_http(&server));
    let params = ConnectorCreateParams {
        scopes: Some(vec!["chat:write".to_string()]),
        client_id: Some("client-abc".to_string()),
        // Write-only: sent here, never present on the response.
        client_secret: Some("secret-xyz".to_string()),
        ..ConnectorCreateParams::new("Slack (support)", "slack", ConnectorAuthMode::OauthStored)
    };

    let created = connectors.create(&params, None).await.unwrap();
    assert_eq!(created.slug, "slack-support");
}

#[tokio::test]
async fn get_update_and_delete_address_one_connector() {
    let server = MockServer::start().await;
    let connector_path = format!("/v1/connectors/{CONNECTOR_ID}");
    Mock::given(method("GET"))
        .and(path(connector_path.clone()))
        .respond_with(ResponseTemplate::new(200).set_body_json(connector_json()))
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(connector_path.clone()))
        // An unset secret must not ride along as null: omitted is "unchanged".
        .and(body_json(json!({ "name": "Slack (renamed)" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(connector_json()))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(connector_path))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;

    let connectors = Connectors::new(build_http(&server));

    let fetched = connectors.get(connector_id(), None).await.unwrap();
    assert_eq!(fetched.id, connector_id());

    let update = ConnectorUpdateParams {
        name: Some("Slack (renamed)".to_string()),
        ..Default::default()
    };
    connectors
        .update(connector_id(), &update, None)
        .await
        .unwrap();

    connectors.delete(connector_id(), None).await.unwrap();
}

#[tokio::test]
async fn authorize_merges_the_connector_id_and_returns_both_expiry_forms() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/oauth/connections/authorize"))
        .and(body_json(json!({
            "connector_id": CONNECTOR_ID,
            "runtime": "support-agent",
            "expires_in": 3600,
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authorize_url": "https://slack.com/oauth/v2/authorize?client_id=abc&state=single-use",
            "expires_in": 3600,
            "expires_at": "2026-08-08T21:00:00Z",
        })))
        .mount(&server)
        .await;

    let connectors = Connectors::new(build_http(&server));
    let params = ConnectorAuthorizeParams {
        runtime: Some("support-agent".into()),
        expires_in: Some(3600),
        ..Default::default()
    };

    let minted = connectors
        .authorize(connector_id(), &params, None)
        .await
        .unwrap();

    assert!(minted.authorize_url.starts_with("https://slack.com/oauth"));
    assert_eq!(minted.expires_in, 3600);
    assert_eq!(minted.expires_at, "2026-08-08T21:00:00Z");
}

#[tokio::test]
async fn authorize_carries_an_asserted_end_customer() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/oauth/connections/authorize"))
        .and(body_json(json!({
            "connector_id": CONNECTOR_ID,
            "runtime": "support-agent",
            "identity": { "user_id": "u_demo" },
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authorize_url": "https://slack.com/oauth/v2/authorize?state=single-use",
            "expires_in": 600,
            "expires_at": "2026-08-08T20:10:00Z",
        })))
        .mount(&server)
        .await;

    let connectors = Connectors::new(build_http(&server));
    let params = ConnectorAuthorizeParams {
        runtime: Some("support-agent".into()),
        // Only the asserted field rides along; the rest stay absent.
        identity: Some(RunnerIdentity {
            user_id: Some("u_demo".to_string()),
            ..Default::default()
        }),
        ..Default::default()
    };

    connectors
        .authorize(connector_id(), &params, None)
        .await
        .unwrap();
}

#[tokio::test]
async fn authorize_integration_sends_the_integration_instead_of_a_connector() {
    let integration = Uuid::parse_str("44444444-4444-4444-4444-444444444444").unwrap();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/oauth/connections/authorize"))
        .and(body_json(json!({ "integration_id": integration })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authorize_url": "https://accounts.google.com/o/oauth2/v2/auth?state=y",
            "expires_in": 600,
            "expires_at": "2026-08-08T20:10:00Z",
        })))
        .expect(1)
        .mount(&server)
        .await;

    let minted = Connectors::new(build_http(&server))
        .authorize_integration(integration, &ConnectorAuthorizeParams::default(), None)
        .await
        .unwrap();

    assert!(minted.authorize_url.ends_with("state=y"));
}

#[tokio::test]
async fn authorize_sends_only_the_connector_when_given_nothing_else() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/oauth/connections/authorize"))
        .and(body_json(json!({ "connector_id": CONNECTOR_ID })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authorize_url": "https://accounts.google.com/o/oauth2/v2/auth?state=x",
            "expires_in": 600,
            "expires_at": "2026-08-08T20:10:00Z",
        })))
        .mount(&server)
        .await;

    let connectors = Connectors::new(build_http(&server));
    let minted = connectors
        .authorize(connector_id(), &ConnectorAuthorizeParams::default(), None)
        .await
        .unwrap();

    assert_eq!(minted.expires_in, 600);
}

#[test]
fn a_website_sign_ins_fields_are_read() {
    let app: introspection_sdk::ConnectorApp = serde_json::from_value(json!({
        "slug": "example",
        "name": "Example",
        "signed_in_url": "https://example.test/home",
        "sign_out_url": "https://example.test/logout",
        "sessions_url": "https://example.test/sessions",
        "sign_in_hosts": ["login.example.test"],
        "domains": ["example.test"]
    }))
    .unwrap();
    assert_eq!(
        app.signed_in_url.as_deref(),
        Some("https://example.test/home")
    );
    assert_eq!(app.sign_in_hosts.unwrap(), ["login.example.test"]);
    assert_eq!(app.domains.unwrap(), ["example.test"]);

    let browser: introspection_sdk::Browser = serde_json::from_value(json!({
        "id": CONNECTOR_ID,
        "live_view_url": "https://dp.test/login#ticket",
        "expires_at": "2026-12-24T00:15:00Z"
    }))
    .unwrap();
    assert_eq!(browser.live_view_url, "https://dp.test/login#ticket");
    assert!(!format!("{browser:?}").contains("ticket"));
}

#[tokio::test]
async fn pipedream_apps_and_progressive_scope_authorization() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/v1/connectors/{CONNECTOR_ID}/apps")))
        .and(query_param("q", "sheets"))
        .and(query_param("limit", "5"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{
                "slug": "google_sheets",
                "name": "Google Sheets",
                "icon_url": "https://assets.example/sheets.png",
                "auth_type": "oauth"
            }]
        })))
        .mount(&server)
        .await;
    let connectors = Connectors::new(build_http(&server));
    let apps = connectors
        .list_apps(
            connector_id(),
            &ConnectorAppListParams {
                query: Some("sheets".into()),
                limit: Some(5),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(apps[0].slug, "google_sheets");

    Mock::given(method("POST"))
        .and(path("/v1/oauth/connections/authorize"))
        .and(body_json(json!({
            "connector_id": CONNECTOR_ID,
            "runtime": "coding-agent",
            "app": "google_sheets",
            "allow_progressive_scopes": true
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authorize_url": "https://pipedream.com/_static/connect.html?app=google_sheets",
            "expires_in": 600,
            "expires_at": "2026-08-08T20:10:00Z"
        })))
        .mount(&server)
        .await;
    connectors
        .authorize(
            connector_id(),
            &ConnectorAuthorizeParams {
                runtime: Some("coding-agent".into()),
                app: Some("google_sheets".to_string()),
                allow_progressive_scopes: true,
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn authorize_surfaces_the_missing_runtime_detail() {
    let server = MockServer::start().await;
    let detail = "`runtime` is required for a slack connector — it names the agent that replies";
    Mock::given(method("POST"))
        .and(path("/v1/oauth/connections/authorize"))
        .respond_with(ResponseTemplate::new(422).set_body_json(json!({ "detail": detail })))
        .mount(&server)
        .await;

    let connectors = Connectors::new(build_http(&server));
    let err = connectors
        .authorize(connector_id(), &ConnectorAuthorizeParams::default(), None)
        .await
        .unwrap_err();

    match err {
        IntrospectionAPIError::Http {
            status, message, ..
        } => {
            assert_eq!(status, 422);
            assert_eq!(message, detail);
        }
        other => panic!("expected an HTTP error, got {other:?}"),
    }
}

#[tokio::test]
async fn a_disabled_deployment_keeps_the_servers_wording() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/v1/connectors/{CONNECTOR_ID}")))
        .respond_with(
            ResponseTemplate::new(404)
                .set_body_json(json!({ "detail": "Connectors are not enabled" })),
        )
        .mount(&server)
        .await;

    let connectors = Connectors::new(build_http(&server));
    let err = connectors.get(connector_id(), None).await.unwrap_err();

    match err {
        IntrospectionAPIError::Http {
            status, message, ..
        } => {
            assert_eq!(status, 404);
            // "not enabled here", not "no such connector".
            assert_eq!(message, "Connectors are not enabled");
        }
        other => panic!("expected an HTTP error, got {other:?}"),
    }
}

#[tokio::test]
async fn connection_token_returns_a_provider_token() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/oauth/connections/token"))
        .and(body_json(json!({
            "connector_id": CONNECTOR_ID,
            "subject": "user",
            "action": "calendar.list",
            "requested_permissions": { "host": "calendar.example.com" },
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "token": "provider-token",
            "token_type": "bearer",
            "expires_at": null,
            "scopes": ["calendar.read"],
        })))
        .mount(&server)
        .await;

    let result = Connectors::new(build_http(&server))
        .connection_token(
            connector_id(),
            &ConnectionTokenParams {
                subject: Some(ConnectionBrokerSubjectType::User),
                action: Some("calendar.list".to_string()),
                requested_permissions: Some(ConnectionMissionConstraints {
                    host: Some("calendar.example.com".to_string()),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    match result {
        ConnectionTokenResult::Token(token) => assert_eq!(token.token, "provider-token"),
        other => panic!("expected token, got {other:?}"),
    }
}

#[tokio::test]
async fn connection_token_names_the_project_and_the_connection() {
    let server = MockServer::start().await;
    // The project rides the query string, never the closed request body.
    Mock::given(method("POST"))
        .and(path("/v1/oauth/connections/token"))
        .and(query_param("project", "support desk"))
        .and(body_json(json!({
            "connector_id": CONNECTOR_ID,
            "connection_id": CONNECTION_ID,
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "token": "provider-token",
            "token_type": "bearer",
        })))
        .mount(&server)
        .await;

    let result = Connectors::new(build_http(&server))
        .connection_token(
            connector_id(),
            &ConnectionTokenParams {
                project: Some("support desk".into()),
                connection_id: Some(connection_id()),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    match result {
        ConnectionTokenResult::Token(token) => assert_eq!(token.token, "provider-token"),
        other => panic!("expected token, got {other:?}"),
    }
}

#[tokio::test]
async fn connection_token_preserves_pending_authorization() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/oauth/connections/token"))
        .respond_with(ResponseTemplate::new(202).set_body_json(json!({
            "status": "authorization_pending",
            "mission_id": "33333333-3333-3333-3333-333333333333",
            "approval_url": "https://consent.example/m/333?cap=secret",
        })))
        .mount(&server)
        .await;

    let result = Connectors::new(build_http(&server))
        .connection_token(connector_id(), &ConnectionTokenParams::default())
        .await
        .unwrap();

    match result {
        ConnectionTokenResult::AuthorizationPending(pending) => {
            assert_eq!(pending.status, "authorization_pending");
        }
        other => panic!("expected pending authorization, got {other:?}"),
    }
}

#[tokio::test]
async fn search_custom_apps_queries_the_open_registry_without_a_connector() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/connectors/custom/apps"))
        .and(query_param("q", "linear"))
        .and(query_param("limit", "5"))
        .and(query_param_is_missing("project"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{
                "slug": "linear",
                "name": "Linear",
                "icon_url": null,
                "description": "Issue tracking",
                "auth_type": null,
                "mcp_url": "https://mcp.linear.app/mcp",
                "docs_url": "https://linear.app/docs/mcp"
            }, {
                "slug": "linear-community",
                "name": "Linear (community)"
            }]
        })))
        .mount(&server)
        .await;

    let connectors = Connectors::new(build_http(&server));
    let apps = connectors
        .search_custom_apps(&ConnectorCustomAppSearchParams {
            limit: Some(5),
            ..ConnectorCustomAppSearchParams::new("linear")
        })
        .await
        .unwrap();

    assert_eq!(apps.len(), 2);
    assert_eq!(
        apps[0].mcp_url.as_deref(),
        Some("https://mcp.linear.app/mcp")
    );
    assert_eq!(
        apps[0].docs_url.as_deref(),
        Some("https://linear.app/docs/mcp")
    );
    // A sparse listing still decodes; the optional fields are simply absent.
    assert!(apps[1].mcp_url.is_none());
    assert!(apps[1].docs_url.is_none());
}

#[tokio::test]
async fn discover_oauth_posts_the_issuer_and_returns_the_registered_client() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/connectors/discover-oauth"))
        .and(body_json(json!({ "issuer": "https://mcp.linear.app/mcp" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "issuer": "https://mcp.linear.app",
            "authorization_endpoint": "https://mcp.linear.app/authorize",
            "token_endpoint": "https://mcp.linear.app/token",
            "registration_endpoint": "https://mcp.linear.app/register",
            "token_endpoint_auth_methods_supported": ["client_secret_post"],
            "code_challenge_methods_supported": ["S256"],
            "scopes_supported": ["read", "write"],
            "client_id_metadata_document_supported": false,
            "resource": "https://mcp.linear.app/mcp",
            "redirect_uri": "https://api.introspection.dev/v1/oauth/connections/callback",
            "client_id": "registered-client",
            "client_secret": "registered-secret",
            "client_registration": "dynamic",
            "revocation_endpoint": "https://mcp.linear.app/revoke"
        })))
        .mount(&server)
        .await;

    let connectors = Connectors::new(build_http(&server));
    let discovered = connectors
        .discover_oauth(&ConnectorOAuthDiscoveryParams::new(
            "https://mcp.linear.app/mcp",
        ))
        .await
        .unwrap();

    assert_eq!(discovered.token_endpoint, "https://mcp.linear.app/token");
    assert_eq!(discovered.scopes_supported, vec!["read", "write"]);
    assert_eq!(discovered.client_id.as_deref(), Some("registered-client"));
    assert_eq!(
        discovered.client_registration,
        Some(ClientRegistrationMethod::Dynamic)
    );
    assert_eq!(
        discovered.revocation_endpoint.as_deref(),
        Some("https://mcp.linear.app/revoke")
    );
}

#[tokio::test]
async fn discover_oauth_decodes_a_provider_without_registration() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/connectors/discover-oauth"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "issuer": "https://auth.example",
            "authorization_endpoint": "https://auth.example/authorize",
            "token_endpoint": "https://auth.example/token",
            "redirect_uri": "https://api.introspection.dev/v1/oauth/connections/callback",
            "client_registration": "something_new"
        })))
        .mount(&server)
        .await;

    let connectors = Connectors::new(build_http(&server));
    let discovered = connectors
        .discover_oauth(&ConnectorOAuthDiscoveryParams::new("https://auth.example"))
        .await
        .unwrap();

    assert!(discovered.client_id.is_none());
    assert!(discovered.revocation_endpoint.is_none());
    assert!(discovered.scopes_supported.is_empty());
    assert!(!discovered.client_id_metadata_document_supported);
    assert_eq!(
        discovered.client_registration,
        Some(ClientRegistrationMethod::Other("something_new".into()))
    );
}

#[tokio::test]
async fn discover_oauth_surfaces_a_failed_discovery() {
    let server = MockServer::start().await;
    let detail = "No OAuth authorization server metadata found";
    Mock::given(method("POST"))
        .and(path("/v1/connectors/discover-oauth"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({ "detail": detail })))
        .mount(&server)
        .await;

    let connectors = Connectors::new(build_http(&server));
    let err = connectors
        .discover_oauth(&ConnectorOAuthDiscoveryParams::new(
            "https://nowhere.example",
        ))
        .await
        .unwrap_err();

    match err {
        IntrospectionAPIError::Http {
            status, message, ..
        } => {
            assert_eq!(status, 400);
            assert_eq!(message, detail);
        }
        other => panic!("expected an HTTP error, got {other:?}"),
    }
}

#[tokio::test]
async fn authorize_carries_an_mcp_endpoint_binding() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/oauth/connections/authorize"))
        .and(body_json(json!({
            "connector_id": CONNECTOR_ID,
            "runtime": "support-agent",
            "binding": {
                "environment": "production",
                "mcp_server_id": "linear",
                "url": "https://mcp.linear.app/mcp",
                "headers": { "X-Workspace": "acme" }
            },
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authorize_url": "https://mcp.linear.app/authorize?state=single-use",
            "expires_in": 600,
            "expires_at": "2026-08-08T20:10:00Z",
        })))
        .mount(&server)
        .await;

    let connectors = Connectors::new(build_http(&server));
    let params = ConnectorAuthorizeParams {
        runtime: Some("support-agent".into()),
        // `name` is unset, so it stays off the wire and defaults server-side.
        binding: Some(ConnectorAuthorizeBinding {
            headers: Some(HashMap::from([("X-Workspace".into(), "acme".into())])),
            ..ConnectorAuthorizeBinding::new("production", "linear", "https://mcp.linear.app/mcp")
        }),
        ..Default::default()
    };

    connectors
        .authorize(connector_id(), &params, None)
        .await
        .unwrap();
}

#[test]
fn aauth_connector_params_read_from_json_and_keep_their_policy_entities() {
    let params: ConnectorCreateParams = serde_json::from_value(json!({
        "name": "Flight Sector booking",
        "provider": "flightsector",
        "auth_mode": "aauth",
        "person_server_url": "https://ps.example",
        "application_id": "00000000-0000-0000-0000-0000000000ee",
        "api_hosts": ["api.booking.example"],
        "policy_entities": [
            {"uid": {"type": "Company", "id": "acme"}, "attrs": {"business_min_level": 5}, "parents": []}
        ]
    }))
    .expect("an aauth connector file parses");
    assert_eq!(params.auth_mode, ConnectorAuthMode::Aauth);
    let entities = params.policy_entities.as_ref().expect("entities kept");
    assert_eq!(entities[0].uid.entity_type, "Company");
    assert_eq!(entities[0].attrs["business_min_level"], json!(5));

    let wire = serde_json::to_value(&params).unwrap();
    assert_eq!(wire["auth_mode"], "aauth");
    assert_eq!(wire["policy_entities"][0]["uid"]["type"], "Company");

    let typo = serde_json::from_value::<ConnectorCreateParams>(json!({
        "name": "x", "provider": "x", "auth_mode": "aauth", "policy_entity": []
    }));
    assert!(
        typo.is_err(),
        "an unknown field in a connector file is refused"
    );
}

#[tokio::test]
async fn connector_calls_send_the_project_selector() {
    let server = MockServer::start().await;
    let connector_path = format!("/v1/connectors/{CONNECTOR_ID}");
    Mock::given(method("GET"))
        .and(path("/v1/connectors"))
        .and(query_param("project", "web"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![connector_json()])))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/connectors"))
        .and(query_param("project", "web"))
        .respond_with(ResponseTemplate::new(201).set_body_json(connector_json()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(connector_path.clone()))
        .and(query_param("project", "web"))
        .respond_with(ResponseTemplate::new(200).set_body_json(connector_json()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(connector_path.clone()))
        .and(query_param("project", "web"))
        .respond_with(ResponseTemplate::new(200).set_body_json(connector_json()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(connector_path))
        .and(query_param("project", "web"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/oauth/connections/authorize"))
        .and(query_param("project", "web"))
        // The selector rides on the query string, never in the body.
        .and(body_json(json!({ "connector_id": CONNECTOR_ID })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authorize_url": "https://slack.com/oauth/v2/authorize?state=s",
            "expires_in": 600,
            "expires_at": "2026-08-08T20:10:00Z",
        })))
        .expect(1)
        .mount(&server)
        .await;

    let connectors = Connectors::new(build_http(&server));
    let web = || Some("web".into());
    let listed: Vec<_> = connectors
        .list(&ConnectorListParams {
            project: web(),
            ..Default::default()
        })
        .collect()
        .await;
    assert_eq!(listed.len(), 1);
    let create = ConnectorCreateParams::new("Slack", "slack", ConnectorAuthMode::OauthStored);
    connectors.create(&create, web()).await.unwrap();
    connectors.get(connector_id(), web()).await.unwrap();
    connectors
        .update(connector_id(), &ConnectorUpdateParams::default(), web())
        .await
        .unwrap();
    connectors.delete(connector_id(), web()).await.unwrap();
    connectors
        .authorize(connector_id(), &ConnectorAuthorizeParams::default(), web())
        .await
        .unwrap();
}

#[test]
fn token_params_read_from_a_json_document() {
    let token: ConnectionTokenParams = serde_json::from_value(json!({
        "connection_id": CONNECTION_ID,
        "subject": "person",
        "action": "send_email",
        "requested_permissions": { "host": "gmail.googleapis.com" },
    }))
    .unwrap();
    assert_eq!(token.connection_id, Some(connection_id()));
    assert_eq!(token.subject, Some(ConnectionBrokerSubjectType::Person));
    assert_eq!(
        token.requested_permissions.unwrap().host.as_deref(),
        Some("gmail.googleapis.com")
    );
    // `project` is a query parameter, not part of the document.
    assert!(token.project.is_none());
    assert!(serde_json::from_value::<ConnectionTokenParams>(json!({
        "project": "web",
    }))
    .is_err());
}

fn webhook_connector_json() -> serde_json::Value {
    json!({
        "id": CONNECTOR_ID,
        "org_id": "00000000-0000-0000-0000-0000000000aa",
        "project_id": "00000000-0000-0000-0000-0000000000bb",
        "created_at": "2026-11-13T00:00:00Z",
        "updated_at": "2026-11-13T00:00:00Z",
        "slug": "ci-alerts",
        "name": "CI alerts",
        "provider": "webhook",
        "auth_mode": "static",
        "environment": "production",
        "status": "active",
        "requires_runtime": false,
    })
}

fn secret_json(id: &str, secret_type: &str, status: &str) -> serde_json::Value {
    json!({
        "id": id,
        "type": secret_type,
        "status": status,
        "created_at": "2026-11-13T00:00:00Z",
    })
}

fn secrets_path() -> String {
    format!("/v1/connectors/{CONNECTOR_ID}/secrets")
}

#[tokio::test]
async fn a_webhook_connector_is_created_without_a_secret() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/connectors"))
        .and(body_json(json!({
            "name": "CI alerts",
            "provider": "webhook",
            "auth_mode": "static",
            "slug": "ci-alerts",
        })))
        .respond_with(ResponseTemplate::new(201).set_body_json(webhook_connector_json()))
        .expect(1)
        .mount(&server)
        .await;

    let connector = Connectors::new(build_http(&server))
        .create(
            &ConnectorCreateParams {
                slug: Some("ci-alerts".into()),
                ..ConnectorCreateParams::webhook("CI alerts")
            },
            None,
        )
        .await
        .unwrap();

    assert_eq!(
        connector.webhook_endpoint("https://api.example.com/"),
        format!("https://api.example.com/v1/webhooks/connectors/{CONNECTOR_ID}")
    );
}

#[tokio::test]
async fn secrets_list_pages_current_first_with_the_project() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(secrets_path()))
        .and(query_param("limit", "10"))
        .and(query_param("project", "web"))
        .and(query_param_is_missing("next"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![
            secret_json("5e6f7a8b", "standard_webhooks", "current"),
            secret_json("1a2b3c4d", "standard_webhooks", "previous"),
        ])))
        .expect(1)
        .mount(&server)
        .await;

    let secrets: Vec<_> = Connectors::new(build_http(&server))
        .secrets
        .list(
            connector_id(),
            &PaginationParams {
                limit: Some(10),
                next: None,
            },
            Some(StringOrUuid::String("web".into())),
        )
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .collect::<Result<_, _>>()
        .unwrap();

    assert_eq!(
        secrets
            .iter()
            .map(|s| (s.id.as_str(), s.secret_type.clone(), s.status.clone()))
            .collect::<Vec<_>>(),
        vec![
            (
                "5e6f7a8b",
                WebhookSecretType::StandardWebhooks,
                WebhookSecretStatus::Current
            ),
            (
                "1a2b3c4d",
                WebhookSecretType::StandardWebhooks,
                WebhookSecretStatus::Previous
            ),
        ]
    );
    assert_eq!(secrets[0].created_at, "2026-11-13T00:00:00Z");
}

#[tokio::test]
async fn secrets_create_names_the_first_type_and_returns_the_secret_once() {
    let server = MockServer::start().await;
    let mut created = secret_json("1a2b3c4d", "bearer", "current");
    created["secret"] = json!("whtok_c2VjcmV0");
    Mock::given(method("POST"))
        .and(path(secrets_path()))
        .and(query_param_is_missing("project"))
        .and(body_json(json!({ "type": "bearer" })))
        .respond_with(ResponseTemplate::new(201).set_body_json(created))
        .expect(1)
        .mount(&server)
        .await;

    let created = Connectors::new(build_http(&server))
        .secrets
        .create(connector_id(), Some(WebhookSecretType::Bearer), None)
        .await
        .unwrap();

    assert_eq!(created.secret.expose(), "whtok_c2VjcmV0");
    assert!(!format!("{created:?}").contains("whtok_c2VjcmV0"));
    assert_eq!(created.webhook_secret.id, "1a2b3c4d");
    assert_eq!(
        created.webhook_secret.secret_type,
        WebhookSecretType::Bearer
    );
    assert_eq!(created.webhook_secret.status, WebhookSecretStatus::Current);
}

#[tokio::test]
async fn secrets_create_without_a_type_sends_an_empty_body_to_rotate() {
    let server = MockServer::start().await;
    let mut created = secret_json("5e6f7a8b", "standard_webhooks", "current");
    created["secret"] = json!("whsec_bmV3");
    Mock::given(method("POST"))
        .and(path(secrets_path()))
        .and(query_param("project", "web"))
        .and(body_json(json!({})))
        .respond_with(ResponseTemplate::new(201).set_body_json(created))
        .expect(1)
        .mount(&server)
        .await;

    let created = Connectors::new(build_http(&server))
        .secrets
        .create(
            connector_id(),
            None,
            Some(StringOrUuid::String("web".into())),
        )
        .await
        .unwrap();

    assert_eq!(created.secret.expose(), "whsec_bmV3");
    assert_eq!(
        created.webhook_secret.secret_type,
        WebhookSecretType::StandardWebhooks
    );
}

#[tokio::test]
async fn secrets_delete_sends_the_kid() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(format!("{}/1a2b3c4d", secrets_path())))
        .and(query_param("project", "web"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    Connectors::new(build_http(&server))
        .secrets
        .delete(
            connector_id(),
            "1a2b3c4d",
            Some(StringOrUuid::String("web".into())),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn secrets_errors_keep_their_status() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(secrets_path()))
        .respond_with(
            ResponseTemplate::new(409)
                .set_body_json(json!({ "detail": "Two secrets are live; delete one first" })),
        )
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!("{}/deadbeef", secrets_path())))
        .respond_with(
            ResponseTemplate::new(404)
                .set_body_json(json!({ "detail": "No live secret has this id" })),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(secrets_path()))
        .respond_with(
            ResponseTemplate::new(404)
                .set_body_json(json!({ "detail": "Webhook connector not found" })),
        )
        .mount(&server)
        .await;

    let secrets = Connectors::new(build_http(&server)).secrets;
    let conflict = secrets
        .create(connector_id(), None, None)
        .await
        .unwrap_err();
    assert!(
        matches!(conflict, IntrospectionAPIError::Http { status: 409, .. }),
        "{conflict:?}"
    );
    let missing = secrets
        .delete(connector_id(), "deadbeef", None)
        .await
        .unwrap_err();
    assert!(
        matches!(missing, IntrospectionAPIError::Http { status: 404, .. }),
        "{missing:?}"
    );
    let not_webhook = secrets
        .list(connector_id(), &PaginationParams::default(), None)
        .next()
        .await
        .unwrap()
        .unwrap_err();
    assert!(
        matches!(not_webhook, IntrospectionAPIError::Http { status: 404, .. }),
        "{not_webhook:?}"
    );
}

#[test]
fn the_removed_secret_fields_are_refused_on_update() {
    for removed in [
        json!({ "rotate_signing_secret": true }),
        json!({ "rotate_signing_secret": { "type": "standard_webhooks" } }),
        json!({ "revoke_signing_secret": "1a2b3c4d" }),
        json!({ "webhook_auth": "bearer" }),
        json!({ "revoke_previous_signing_secret": true }),
    ] {
        assert!(serde_json::from_value::<ConnectorUpdateParams>(removed).is_err());
    }
}

#[test]
fn an_unknown_secret_type_or_status_is_kept() {
    let secret: introspection_sdk::WebhookSecret =
        serde_json::from_value(secret_json("1a2b3c4d", "hmac_v2", "retiring")).unwrap();
    assert_eq!(
        secret.secret_type,
        WebhookSecretType::Unknown(json!("hmac_v2"))
    );
    assert_eq!(
        secret.status,
        WebhookSecretStatus::Unknown(json!("retiring"))
    );
    assert_eq!(
        serde_json::to_value(&secret).unwrap(),
        secret_json("1a2b3c4d", "hmac_v2", "retiring")
    );
}

#[tokio::test]
async fn secrets_delete_encodes_the_id_and_refuses_a_dot_segment() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(format!("{}/a%2Fb", secrets_path())))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let secrets = Connectors::new(build_http(&server)).secrets;
    secrets.delete(connector_id(), "a/b", None).await.unwrap();
    for bad in ["", ".", ".."] {
        assert!(secrets.delete(connector_id(), bad, None).await.is_err());
    }
}
