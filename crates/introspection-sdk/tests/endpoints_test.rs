//! Integration tests for the endpoints CP surface (`client.endpoints`),
//! backed by `wiremock`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use introspection_sdk::api::{HttpClient, HttpConfig};
use introspection_sdk::{
    EndpointKind, EndpointListParams, Endpoints, InferenceBackend, InferenceStatus,
    PaginationParams, RecipeTrainingProvider,
};
use serde_json::json;
use uuid::Uuid;
use wiremock::matchers::{method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ENDPOINT_ID: &str = "11111111-1111-1111-1111-111111111111";
const CONNECTOR_ID: &str = "22222222-2222-2222-2222-222222222222";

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

fn endpoint_json() -> serde_json::Value {
    json!({
        "id": ENDPOINT_ID,
        "org_id": "00000000-0000-0000-0000-0000000000aa",
        "project_id": "00000000-0000-0000-0000-0000000000bb",
        "created_at": "2026-10-01T00:00:00Z",
        "updated_at": "2026-10-01T00:00:00Z",
        "name": "CRM",
        "host": "mcp.crm.example",
        "base_url": "https://mcp.crm.example/mcp",
        "kind": "mcp",
        "metadata": {
            "mcp_server_id": "crm",
            "connector_id": CONNECTOR_ID,
            "extra_hosts": [],
            "auth_audience": null,
            "region": "eu",
        },
        "assertion_claims": null,
        "runtime_id": null,
        "runtime_group_id": null,
        "environment": null,
        "verify_path": null,
        "headers": {"X-Api-Key": "${CRM_KEY}"},
        "header_names": ["X-Api-Key"],
        "credential_refs": ["CRM_KEY"],
        "last_verified_at": null,
        "authorized_application_id": null,
        "created_by_member_id": "00000000-0000-0000-0000-0000000000cc",
    })
}

#[tokio::test]
async fn list_finds_the_mcp_binding_for_a_server() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/endpoints"))
        .and(query_param("project", "support"))
        .and(query_param("kind", "mcp"))
        .and(query_param("mcp_server_id", "crm"))
        .and(query_param("limit", "100"))
        .and(query_param_is_missing("runtime"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "records": [endpoint_json()],
            "count": 1,
            "next": null,
        })))
        .mount(&server)
        .await;

    let page = Endpoints::new(build_http(&server))
        .list(&EndpointListParams {
            project: Some("support".into()),
            kind: Some(EndpointKind::Mcp),
            mcp_server_id: Some("crm".into()),
            pagination: PaginationParams {
                limit: Some(100),
                next: None,
            },
            ..Default::default()
        })
        .next_page()
        .await
        .unwrap()
        .unwrap();

    let endpoint = &page.records[0];
    assert_eq!(endpoint.kind, EndpointKind::Mcp);
    assert_eq!(
        endpoint.base_url.as_deref(),
        Some("https://mcp.crm.example/mcp")
    );
    assert_eq!(endpoint.metadata.mcp_server_id.as_deref(), Some("crm"));
    assert_eq!(
        endpoint.metadata.connector_id,
        Some(Uuid::parse_str(CONNECTOR_ID).unwrap())
    );
    assert_eq!(endpoint.metadata.other["region"], "eu");
    assert_eq!(endpoint.header_names, vec!["X-Api-Key".to_string()]);
    assert!(endpoint.runtime_id.is_none() && endpoint.runtime_group_id.is_none());
}

#[tokio::test]
async fn get_reads_one_binding_and_keeps_an_unknown_kind() {
    let server = MockServer::start().await;
    let mut body = endpoint_json();
    body["kind"] = json!("websocket");
    Mock::given(method("GET"))
        .and(path(format!("/v1/endpoints/{ENDPOINT_ID}")))
        .and(query_param_is_missing("project"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(&server)
        .await;

    let endpoint = Endpoints::new(build_http(&server))
        .get(Uuid::parse_str(ENDPOINT_ID).unwrap(), None)
        .await
        .unwrap();

    assert_eq!(endpoint.kind, EndpointKind::Other("websocket".into()));
    assert_eq!(endpoint.kind.as_str(), "websocket");
}

#[test]
fn a_null_metadata_reads_as_empty() {
    let mut row = endpoint_json();
    row["metadata"] = serde_json::Value::Null;
    let endpoint: introspection_sdk::Endpoint = serde_json::from_value(row).unwrap();
    assert_eq!(endpoint.metadata, Default::default());
    // Written back, it is an object, not a null.
    assert!(serde_json::to_value(&endpoint).unwrap()["metadata"].is_object());

    let mut row = endpoint_json();
    row.as_object_mut().unwrap().remove("metadata");
    let endpoint: introspection_sdk::Endpoint = serde_json::from_value(row).unwrap();
    assert_eq!(endpoint.metadata, Default::default());
}

#[test]
fn a_null_page_of_records_reads_as_empty() {
    let page: introspection_sdk::Paginated<introspection_sdk::Endpoint> =
        serde_json::from_value(json!({"records": null, "count": 0, "next": null})).unwrap();
    assert!(page.records.is_empty());
    let page: introspection_sdk::Paginated<introspection_sdk::Endpoint> =
        serde_json::from_value(json!({"count": 0})).unwrap();
    assert!(page.records.is_empty());
    let page: introspection_sdk::Paginated<introspection_sdk::Endpoint> =
        serde_json::from_value(json!({"records": [endpoint_json()], "count": 1})).unwrap();
    assert_eq!(page.records.len(), 1);
}

#[tokio::test]
async fn a_training_endpoint_names_its_kind_and_provider() {
    let server = MockServer::start().await;
    let mut training = endpoint_json();
    training["kind"] = json!("training");
    training["host"] = json!("api.fireworks.ai");
    training["training_provider"] = json!("fireworks");
    let mut mcp = endpoint_json();
    mcp["training_provider"] = json!(null);
    Mock::given(method("GET"))
        .and(path("/v1/endpoints"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "records": [training, mcp],
            "count": 2,
            "next": null,
        })))
        .mount(&server)
        .await;

    let page = Endpoints::new(build_http(&server))
        .list(&EndpointListParams::default())
        .next_page()
        .await
        .unwrap()
        .unwrap();

    assert_eq!(page.records[0].kind, EndpointKind::Training);
    assert_eq!(
        page.records[0].training_provider,
        Some(RecipeTrainingProvider::Fireworks)
    );
    assert_eq!(page.records[1].training_provider, None);
}

fn inference_endpoint_json(status: &str) -> serde_json::Value {
    let mut inference = endpoint_json();
    inference["kind"] = json!("inference");
    inference["name"] = json!("prompt-router-tuned");
    inference["host"] = json!("model-abc123.api.baseten.co");
    inference["metadata"] = json!({});
    inference["headers"] = json!({"Authorization": "Api-Key ${BASETEN_API_KEY}"});
    inference["header_names"] = json!(["Authorization"]);
    inference["credential_refs"] = json!(["BASETEN_API_KEY"]);
    inference["inference"] = json!({
        "backend": "baseten",
        "training_task_id": "01a232ce-ecfd-7686-a105-bdc2b67d9862",
        "checkpoint": "bt://loops:qzkmg8q/sampler_weights/final",
        "base_model": "zai-org/GLM-5.3-Flash",
        "instance_type": "RTX-PRO-6000:8",
        "min_replicas": 0,
        "max_replicas": 1,
        "hf_secret_name": null,
        "hf_endpoint_id": "44444444-4444-4444-4444-444444444444",
        "deploy_id": "33333333-3333-3333-3333-333333333333",
        "status": status,
        "failure_reason": null,
        "base_url": "https://model-abc123.api.baseten.co/environments/production/sync/v1",
        "model": "abc123",
        "backend_ref": {"model_id": "abc123", "deployment_id": "dep1"},
        "requested_at": "2026-12-01T00:00:00Z",
        "updated_at": "2026-12-01T00:05:00Z",
    });
    inference
}

#[tokio::test]
async fn an_inference_endpoint_reads_its_deployment() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/v1/endpoints/{ENDPOINT_ID}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(inference_endpoint_json("active")))
        .mount(&server)
        .await;

    let endpoint = Endpoints::new(build_http(&server))
        .get(Uuid::parse_str(ENDPOINT_ID).unwrap(), None)
        .await
        .unwrap();

    assert_eq!(endpoint.kind, EndpointKind::Inference);
    let inference = endpoint
        .inference
        .expect("an inference endpoint has its deployment");
    assert_eq!(inference.backend, InferenceBackend::Baseten);
    assert_eq!(inference.status, InferenceStatus::Active);
    assert_eq!(inference.model.as_deref(), Some("abc123"));
    assert_eq!(inference.backend_ref["model_id"], "abc123");
}

#[test]
fn an_inference_status_this_build_predates_still_decodes() {
    let endpoint: introspection_sdk::Endpoint =
        serde_json::from_value(inference_endpoint_json("draining")).unwrap();
    assert_eq!(
        endpoint.inference.unwrap().status,
        InferenceStatus::Unknown(json!("draining"))
    );
}

#[test]
fn a_baseten_training_key_names_its_provider() {
    let mut training = endpoint_json();
    training["kind"] = json!("training");
    training["training_provider"] = json!("baseten");
    let endpoint: introspection_sdk::Endpoint = serde_json::from_value(training).unwrap();
    assert_eq!(
        endpoint.training_provider,
        Some(RecipeTrainingProvider::Baseten)
    );
}

#[cfg(feature = "authoring")]
#[tokio::test]
async fn creating_an_inference_endpoint_sends_its_deployment() {
    use introspection_sdk::{EndpointCreateParams, EndpointInferenceSpec, Secret};
    use wiremock::matchers::body_json;

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/endpoints"))
        .and(body_json(json!({
            "name": "prompt-router-tuned",
            "host": "api.baseten.co",
            "kind": "inference",
            "headers": {"Authorization": "Api-Key ${BASETEN_API_KEY}"},
            "inference": {
                "backend": "baseten",
                "checkpoint": "bt://loops:qzkmg8q/sampler_weights/final",
                "base_model": "zai-org/GLM-5.3-Flash",
                "instance_type": "RTX-PRO-6000:8",
                "min_replicas": 0,
                "max_replicas": 1,
                "hf_endpoint_id": "44444444-4444-4444-4444-444444444444",
            },
        })))
        .respond_with(
            ResponseTemplate::new(202).set_body_json(inference_endpoint_json("deploying")),
        )
        .mount(&server)
        .await;

    let mut params = EndpointCreateParams::new("prompt-router-tuned", "api.baseten.co");
    params.kind = Some(EndpointKind::Inference);
    params.headers.insert(
        "Authorization".to_string(),
        Secret::from("Api-Key ${BASETEN_API_KEY}"),
    );
    params.inference = Some(EndpointInferenceSpec::new(
        InferenceBackend::Baseten,
        "bt://loops:qzkmg8q/sampler_weights/final",
        "zai-org/GLM-5.3-Flash",
        "RTX-PRO-6000:8",
    ));
    if let Some(spec) = params.inference.as_mut() {
        spec.hf_endpoint_id =
            Some(Uuid::parse_str("44444444-4444-4444-4444-444444444444").unwrap());
    }
    let endpoint = Endpoints::new(build_http(&server))
        .create(&params, None)
        .await
        .unwrap();

    assert_eq!(
        endpoint.inference.unwrap().status,
        InferenceStatus::Deploying
    );
}

#[cfg(feature = "authoring")]
#[test]
fn disabling_an_inference_endpoint_sends_only_enabled() {
    use introspection_sdk::{EndpointInferenceReplicas, EndpointUpdateParams};

    let params = EndpointUpdateParams {
        inference: Some(EndpointInferenceReplicas {
            enabled: Some(false),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_value(&params).unwrap(),
        json!({"inference": {"enabled": false}})
    );
    let endpoint: introspection_sdk::Endpoint =
        serde_json::from_value(inference_endpoint_json("disabled")).unwrap();
    assert_eq!(
        endpoint.inference.unwrap().status,
        InferenceStatus::Disabled
    );
}
