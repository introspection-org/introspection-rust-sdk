//! Steps 5 to 8: what a runtime reads (a credential, a variable), the MCP
//! connector, the runtime versions, and the grant that binds them.

use std::collections::BTreeMap;
use std::time::Duration;

use introspection_sdk::{
    ConnectionTokenParams, ConnectionTokenResult, ConnectorAppListParams, ConnectorAuthMode,
    ConnectorAuthorizeBinding, ConnectorAuthorizeParams, ConnectorCreateParams,
    ConnectorCustomAppSearchParams, ConnectorListParams, ConnectorOAuthDiscoveryParams,
    ConnectorUpdateParams, CredentialCreateParams, CredentialUpdateParams, EndpointCreateParams,
    EndpointKind, EndpointListParams, EndpointMcpCheckRequest, EndpointUpdateParams,
    IntrospectionClient, Lane, MemberConnectionListParams, Runtime, RuntimeCreateParams,
    RuntimeListParams, RuntimeSettingListParams, RuntimeUpdateParams, Secret, VariableCreateParams,
    VariableKind, VariableUpdateParams,
};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::proxy::Exchange;
use crate::steps::expect_refused;
use crate::support::{assert_stable, connection_snapshot, settled, walk, without};
use crate::{set, Walk};

pub async fn credential_and_variable(w: &mut Walk) {
    let sa = w.sa();
    let project = w.project_id();
    let credential = sa
        .credentials()
        .create(
            &CredentialCreateParams {
                name: walk::CREDENTIAL_NAME.into(),
                secret: Secret::new(walk::CREDENTIAL_SECRET),
                runtime_id: None,
                runtime_group_id: None,
                environment: None,
            },
            Some(project.into()),
        )
        .await
        .expect("create the credential");
    // A secret never reads back: `Credential` has no field to hold one.
    assert_stable!(credential, @r#"
    {
      "created_at": "[timestamp]",
      "created_by_member_id": "[uuid]",
      "has_secret": true,
      "id": "[uuid]",
      "name": "WALK_SECRET",
      "org_id": "[uuid]",
      "project_id": "[uuid]",
      "secret_display": "walk***0001",
      "secret_set_at": "[timestamp]",
      "updated_at": "[timestamp]"
    }
    "#);
    let q = RuntimeSettingListParams {
        project: Some(project.into()),
        ..Default::default()
    };
    let listed = sa
        .credentials()
        .list(&q)
        .collect_all(0)
        .await
        .expect("list credentials");
    assert!(listed.iter().any(|c| c.id == credential.id));
    let read = sa
        .credentials()
        .get(credential.id, Some(project.into()))
        .await
        .expect("read the credential");
    assert_eq!(read.name, walk::CREDENTIAL_NAME);
    sa.credentials()
        .update(
            credential.id,
            &CredentialUpdateParams {
                secret: Some(Secret::new(format!("{}-rotated", walk::CREDENTIAL_SECRET))),
                // `null`: shared across every lane, as it already is.
                environment: Some(None),
                ..Default::default()
            },
            Some(project.into()),
        )
        .await
        .expect("rotate the credential");
    variable(&sa, project).await;
}

async fn variable(sa: &IntrospectionClient, project: Uuid) {
    let q = RuntimeSettingListParams {
        project: Some(project.into()),
        ..Default::default()
    };
    let variable = sa
        .variables()
        .create(
            &VariableCreateParams {
                name: walk::VARIABLE_NAME.into(),
                kind: Some(VariableKind::Value),
                value: Some(walk::VARIABLE_VALUE.into()),
                runtime_id: None,
                runtime_group_id: None,
                environment: None,
            },
            Some(project.into()),
        )
        .await
        .expect("create the variable");
    assert_stable!(variable, @r#"
    {
      "created_at": "[timestamp]",
      "created_by_member_id": "[uuid]",
      "id": "[uuid]",
      "kind": "value",
      "name": "WALK_MARKER",
      "org_id": "[uuid]",
      "project_id": "[uuid]",
      "updated_at": "[timestamp]",
      "value": "walk-marker-7f3a"
    }
    "#);
    let listed = sa
        .variables()
        .list(&q)
        .collect_all(0)
        .await
        .expect("list variables");
    assert!(listed.iter().any(|v| v.id == variable.id));
    let staged = sa
        .variables()
        .update(
            variable.id,
            &VariableUpdateParams {
                environment: Some(Some(Lane::Staging)),
                ..Default::default()
            },
            Some(project.into()),
        )
        .await
        .expect("move the variable to staging");
    assert_eq!(staged.environment, Some(Lane::Staging));
    // `null` makes it shared across every lane again, which the runtime's
    // production lane reads later.
    let updated = sa
        .variables()
        .update(
            variable.id,
            &VariableUpdateParams {
                value: Some(walk::VARIABLE_VALUE.into()),
                environment: Some(None),
                ..Default::default()
            },
            Some(project.into()),
        )
        .await
        .expect("update the variable");
    assert_eq!(updated.value.as_deref(), Some(walk::VARIABLE_VALUE));
    assert_eq!(updated.environment, None);
}

pub async fn connector(w: &mut Walk) {
    let sa = w.sa();
    let project = w.project_id();
    let discovered = sa
        .connectors()
        .discover_oauth(&ConnectorOAuthDiscoveryParams {
            issuer: walk::MCP_ISSUER.into(),
        })
        .await
        .expect("discover the issuer's OAuth metadata");
    assert!(!discovered.authorization_endpoint.is_empty());
    // Naming the issuer alone makes the Control Plane discover the endpoints,
    // register a client dynamically and record PKCE support.
    let connector = sa
        .connectors()
        .create(
            &ConnectorCreateParams {
                name: walk::CONNECTOR_NAME.into(),
                slug: Some(walk::CONNECTOR_NAME.into()),
                provider: walk::CONNECTOR_NAME.into(),
                auth_mode: ConnectorAuthMode::OauthStored,
                issuer: Some(walk::MCP_ISSUER.into()),
                api_hosts: Some(vec![walk::MCP_HOST.into()]),
                environment: None,
                agent_member_id: None,
                authorization_endpoint: None,
                token_endpoint: None,
                scopes: None,
                client_id: None,
                client_secret: None,
                signing_secret: None,
                metadata: None,
                person_server_url: None,
                application_id: None,
                assertion_audience: None,
                assertion_algorithm: None,
                webhook_url: None,
                policy_entities: None,
            },
            Some(project.into()),
        )
        .await
        .expect("create the connector");
    // A server that records the issuer's revocation endpoint sends it in the
    // OAuth metadata, and an older one doesn't, so the snapshot leaves it out.
    let mut snapshot = serde_json::to_value(&connector).expect("snapshot JSON");
    if let Some(revocation) = snapshot
        .pointer_mut("/metadata/oauth")
        .and_then(Value::as_object_mut)
        .and_then(|oauth| oauth.remove("revocation_endpoint"))
    {
        assert!(
            revocation
                .as_str()
                .is_some_and(|url| url.starts_with("http")),
            "the revocation endpoint is a URL: {revocation}"
        );
    }
    assert_stable!(snapshot, @r#"
    {
      "agent_member_id": "[uuid]",
      "api_hosts": [
        "example-server.modelcontextprotocol.io"
      ],
      "auth_mode": "oauth_stored",
      "authorization_endpoint": "[url]",
      "client_id": "[uuid]",
      "created_at": "[timestamp]",
      "created_by_member_id": "[uuid]",
      "environment": "production",
      "id": "[uuid]",
      "metadata": {
        "issuer": "[url]",
        "oauth": {
          "client_registration": "dynamic",
          "code_challenge_methods_supported": [
            "S256"
          ],
          "registration_endpoint": "[url]",
          "resource": "[url]",
          "token_endpoint_auth_methods_supported": [
            "none"
          ]
        }
      },
      "name": "hello-mcp",
      "org_id": "[uuid]",
      "project_id": "[uuid]",
      "provider": "hello-mcp",
      "requires_runtime": false,
      "scopes": [],
      "slug": "hello-mcp",
      "status": "pending",
      "token_endpoint": "[url]",
      "updated_at": "[timestamp]"
    }
    "#);
    let read = sa
        .connectors()
        .get(connector.id, Some(project.into()))
        .await
        .expect("read the connector");
    assert_eq!(read.slug, walk::CONNECTOR_NAME);
    let listed = sa
        .connectors()
        .list(&ConnectorListParams {
            project: Some(project.into()),
            ..Default::default()
        })
        .collect_all(0)
        .await
        .expect("list connectors");
    assert!(listed.iter().any(|c| c.id == connector.id));
    let name = format!("{} (walk)", walk::CONNECTOR_NAME);
    let updated = sa
        .connectors()
        .update(
            connector.id,
            &ConnectorUpdateParams {
                name: Some(name.clone()),
                ..Default::default()
            },
            Some(project.into()),
        )
        .await
        .expect("rename the connector");
    assert_eq!(updated.name, name);
    // Only a Pipedream connector has an app catalogue; a custom connector
    // picks from the open MCP registry instead.
    expect_refused(
        sa.connectors()
            .list_apps(
                connector.id,
                &ConnectorAppListParams {
                    limit: Some(5),
                    ..Default::default()
                },
            )
            .await,
        422,
    );
    sa.connectors()
        .search_custom_apps(&ConnectorCustomAppSearchParams {
            query: "echo".into(),
            limit: Some(5),
            filters: None,
        })
        .await
        .expect("search the MCP registry");
    w.connector = Some(connector);
}

async fn runtimes(
    client: &IntrospectionClient,
    project: Uuid,
) -> introspection_sdk::api::ApiResult<Vec<Runtime>> {
    client
        .runtimes()
        .list(&RuntimeListParams {
            project: Some(project.to_string()),
            runtime: Some(walk::RUNTIME_SLUG.into()),
            ..Default::default()
        })
        .collect_all(0)
        .await
}

/// The bake's end: ready, or a panic carrying the bake's error.
fn baked(runtime: &Runtime) -> bool {
    match runtime.image_build_status.as_deref() {
        Some("failed") => panic!(
            "bake failed: {}",
            runtime
                .image_build_error_message
                .as_deref()
                .unwrap_or_default()
        ),
        status => status == Some("ready"),
    }
}

/// The runtime was built from the recipe's commit; a server that predates
/// it sends no `git_commit_sha`.
fn assert_built_from(runtime: &Runtime, recipe_sha: &str) {
    assert!(runtime
        .git_commit_sha
        .as_deref()
        .is_none_or(|sha| sha == recipe_sha));
}

/// The runtime without what moves between the recording and a live run:
/// `git_commit_sha`, `disabled_at` and `enabled`, which the recording predates, and the image metadata
/// past its five declared fields, which is whatever the data plane reports
/// (tool versions, say) and changes with a release.
fn runtime_snapshot(runtime: &Runtime) -> Value {
    const DECLARED: [&str; 5] = [
        "image_tag",
        "built_at",
        "size_bytes",
        "external_image_name",
        "verdict_by",
    ];
    let mut value = without(runtime, &["git_commit_sha", "disabled_at", "enabled"]);
    if let Some(Value::Object(metadata)) = value.get_mut("image_build_metadata") {
        metadata.retain(|key, _| DECLARED.contains(&key.as_str()));
    }
    // Lanes come back in the order the runtime was promoted to them.
    if let Some(Value::Array(environments)) = value.get_mut("environments") {
        environments.sort_by_key(|a| a.to_string());
    }
    value
}

/// The push-versioned runtime's config is its manifest's: the template
/// repository's later commits declare no connectors.
fn assert_manifest_config(runtime: &Runtime) {
    let config = runtime.config_json.clone().unwrap_or_default();
    let connectors = BTreeMap::from([("connectors".to_string(), json!([walk::CONNECTOR_NAME]))]);
    assert!(
        config.is_empty() || config == connectors,
        "the manifest's runtime config: {config:?}"
    );
}

pub async fn runtime(w: &mut Walk) {
    let sa = w.sa();
    let project = w.project_id();
    let creds = set(&w.sa, "the service account");
    let recipe_sha = set(&w.recipe, "the recipe").git_commit_sha.clone();
    let recipe = set(&w.recipe, "the recipe").id;
    let bake = Duration::from_secs(30 * 60);
    // The push versioned the group at the recipe's commit; that version is
    // the runtime the walk runs on, and the API creates the next one.
    let quiet = creds.quiet();
    // The owner's list, since the service account's is scoped to its lane.
    let owner_quiet = w.owner.quiet();
    let versioned = settled(
        w.mode,
        "push-versioned runtime bake",
        bake,
        || runtimes(&sa, project),
        || runtimes(&owner_quiet, project),
        |rows: &Vec<Runtime>| {
            rows.iter()
                .find(|r| r.recipe_id == Some(recipe))
                .is_some_and(baked)
        },
    )
    .await;
    let runtime = versioned
        .into_iter()
        .find(|r| r.recipe_id == Some(recipe))
        .expect("the push-versioned runtime");
    assert_built_from(&runtime, &recipe_sha);
    // The description and config are the template repository's manifest's.
    assert_manifest_config(&runtime);
    assert_stable!(runtime_snapshot(&runtime), { ".description" => "[template's]", ".config_json" => "[template's]" }, @r#"
    {
      "config_json": "[template's]",
      "created_at": "[timestamp]",
      "created_by_member_id": "[uuid]",
      "description": "[template's]",
      "environments": [
        "production",
        "staging"
      ],
      "id": "[uuid]",
      "image_build_metadata": {
        "built_at": "[timestamp]",
        "external_image_name": "[redacted]",
        "image_tag": "[redacted]",
        "size_bytes": "[number]",
        "verdict_by": "[timestamp]"
      },
      "image_build_status": "ready",
      "kind": "byor",
      "llm_mode": "managed",
      "name": "hello-mcp",
      "org_id": "[uuid]",
      "project_id": "[uuid]",
      "recipe_id": "[uuid]",
      "recipe_kind": "production",
      "recipe_ref": "main",
      "runtime_group_id": "[uuid]",
      "runtime_group_type": "custom",
      "slug": "hello-mcp",
      "updated_at": "[timestamp]"
    }
    "#);

    // A version's identity in its group is its recipe, so the next version
    // pins the walk's own recipe of the same commit.
    let created = sa
        .runtimes()
        .create(&RuntimeCreateParams {
            slug: Some(walk::RUNTIME_SLUG.into()),
            config_json: Some(BTreeMap::from([(
                "connectors".to_string(),
                json!([walk::CONNECTOR_NAME]),
            )])),
            ..RuntimeCreateParams::new(
                project,
                set(&w.pinned_recipe, "the pinned recipe").id,
                walk::RUNTIME_SLUG,
            )
        })
        .await
        .expect("create the next runtime version");
    assert_eq!(created.runtime_group_id, runtime.runtime_group_id);
    let runtime_v2 = settled(
        w.mode,
        "runtime bake",
        bake,
        || sa.runtimes().get(created.id, None),
        || quiet.runtimes().get(created.id, None),
        baked,
    )
    .await;
    let described = sa
        .runtimes()
        .update(
            runtime_v2.id,
            None,
            &RuntimeUpdateParams {
                description: Some(Some("the walk's own version".into())),
                ..Default::default()
            },
        )
        .await
        .expect("describe the version");
    assert_eq!(
        described.description.as_deref(),
        Some("the walk's own version")
    );
    // Withdraw the version and restore it; the restore sends a null reason.
    let yanked = sa
        .runtimes()
        .update(
            runtime_v2.id,
            None,
            &RuntimeUpdateParams::yank(Some("the walk withdraws it".into())),
        )
        .await
        .expect("yank the version");
    assert!(yanked.yanked_at.is_some());
    assert_eq!(
        yanked.yanked_reason.as_deref(),
        Some("the walk withdraws it")
    );
    let restored = sa
        .runtimes()
        .update(runtime_v2.id, None, &RuntimeUpdateParams::unyank())
        .await
        .expect("restore the version");
    assert!(restored.yanked_at.is_none());
    assert!(restored.yanked_reason.is_none());
    // The list serves the group's live version, the newest one.
    let listed = runtimes(&sa, project).await.expect("list runtimes");
    assert!(listed
        .iter()
        .any(|r| r.runtime_group_id == runtime.runtime_group_id));
    w.runtime = Some(runtime);
    w.runtime_v2 = Some(runtime_v2);
}

pub async fn connection_and_endpoint(w: &mut Walk) {
    let sa = w.sa();
    let project = w.project_id();
    let connector = set(&w.connector, "the connector").id;
    let group = set(&w.runtime, "the runtime")
        .runtime_group_id
        .expect("a runtime group");
    let return_url = format!("{}/walk/connected", w.settings.base_api_url);
    let started = sa
        .connectors()
        .authorize(
            connector,
            &ConnectorAuthorizeParams {
                runtime: Some(group.into()),
                return_url: Some(return_url.clone()),
                binding: Some(ConnectorAuthorizeBinding {
                    environment: "production".into(),
                    mcp_server_id: walk::MCP_SERVER_ID.into(),
                    url: walk::MCP_ENDPOINT.into(),
                    name: None,
                    headers: None,
                }),
                ..Default::default()
            },
            Some(project.into()),
        )
        .await
        .expect("start the grant");
    let landed = follow_authorization(w, &started.authorize_url, &return_url).await;
    let query: std::collections::HashMap<String, String> =
        landed.query_pairs().into_owned().collect();
    assert_eq!(query.get("status").map(String::as_str), Some("active"));
    let connection_id: Uuid = query["connection_id"].parse().expect("a connection id");
    // `/v1/connections` lists the project's connection rows: the project's
    // own grant on the walk's connector, and no member's. Read with the
    // owner's token, since a project's own grant is an administrator's to see.
    let listed = w
        .member()
        .connections()
        .list(&MemberConnectionListParams::default())
        .collect_all(0)
        .await
        .expect("list connections");
    let connection = listed
        .iter()
        .find(|c| c.id == connection_id)
        .expect("the grant's connection");
    assert_eq!(connection.connector.as_ref().map(|c| c.id), Some(connector));
    assert!(listed.iter().all(|c| c.integration_id.is_none()));
    let listed: Vec<_> = listed.iter().map(connection_snapshot).collect();
    assert_stable!(listed, @r#"
    [
      {
        "app": "hello-mcp",
        "connector": {
          "id": "[uuid]",
          "provider": "hello-mcp",
          "slug": "hello-mcp"
        },
        "created_at": "[timestamp]",
        "created_by_member_id": "[uuid]",
        "healthy": true,
        "id": "[uuid]",
        "last_verified_at": "[timestamp]",
        "owner": "project",
        "status": "active",
        "subject_type": "app",
        "updated_at": "[timestamp]"
      }
    ]
    "#);

    endpoint(&sa, project).await;
    let token = sa
        .connectors()
        .connection_token(connector, &ConnectionTokenParams::default())
        .await
        .expect("read the connection's token");
    let ConnectionTokenResult::Token(token) = token else {
        panic!("an app connection's token, not a pending authorization");
    };
    assert_stable!(token, @r#"
    {
      "expires_at": "[timestamp]",
      "scopes": [],
      "token": "[redacted]",
      "token_type": "bearer"
    }
    "#);
    let runtime = set(&w.runtime, "the runtime").id;
    let requirements = sa
        .runtimes()
        .get_with_mcp_requirements(runtime, None)
        .await
        .expect("read the runtime's MCP requirements")
        .mcp_requirements
        .expect("the requirements asked for");
    assert_stable!(requirements, @"[]");
}

async fn endpoint(sa: &IntrospectionClient, project: Uuid) {
    let endpoints = sa
        .endpoints()
        .list(&EndpointListParams {
            project: Some(project.into()),
            mcp_server_id: Some(walk::MCP_SERVER_ID.into()),
            ..Default::default()
        })
        .collect_all(0)
        .await
        .expect("list endpoints");
    let endpoint = endpoints.into_iter().next().expect("the grant's endpoint");
    // How far the worker got with the check depends on when this reads it.
    assert_stable!(endpoint, { ".mcp_check" => "[worker-owned]" }, @r#"
    {
      "base_url": "[url]",
      "created_at": "[timestamp]",
      "created_by_member_id": "[uuid]",
      "credential_refs": [],
      "environment": "production",
      "header_names": [],
      "headers": {},
      "host": "example-server.modelcontextprotocol.io",
      "id": "[uuid]",
      "kind": "mcp",
      "mcp_check": "[worker-owned]",
      "metadata": {
        "connector_id": "[uuid]",
        "extra_hosts": [],
        "mcp_server_id": "hello-mcp"
      },
      "name": "hello-mcp",
      "org_id": "[uuid]",
      "project_id": "[uuid]",
      "runtime_group_id": "[uuid]",
      "updated_at": "[timestamp]"
    }
    "#);
    let read = sa
        .endpoints()
        .get(endpoint.id, Some(project.into()))
        .await
        .expect("read the endpoint");
    assert_eq!(read.kind.as_str(), "mcp");
    let renamed = sa
        .endpoints()
        .update(
            endpoint.id,
            &EndpointUpdateParams {
                name: Some("hello-mcp (walk)".into()),
                ..Default::default()
            },
            Some(project.into()),
        )
        .await
        .expect("rename the endpoint");
    assert_eq!(renamed.name, "hello-mcp (walk)");
    let rechecked = sa
        .endpoints()
        .update(
            endpoint.id,
            &EndpointUpdateParams {
                mcp_check: Some(EndpointMcpCheckRequest::default()),
                ..Default::default()
            },
            Some(project.into()),
        )
        .await
        .expect("ask for a fresh MCP check");
    assert!(rechecked.mcp_check.is_some());
    api_endpoint(sa, project).await;
}

/// An `api` binding the walk writes itself: created with a literal header,
/// re-scoped to every environment, and deleted. The create upserts by host,
/// so a crashed run's leftover is reused rather than duplicated.
async fn api_endpoint(sa: &IntrospectionClient, project: Uuid) {
    let created = sa
        .endpoints()
        .create(
            &EndpointCreateParams {
                kind: Some(EndpointKind::Api),
                headers: BTreeMap::from([(
                    "X-Walk-Key".to_string(),
                    Secret::new(walk::API_ENDPOINT_HEADER),
                )]),
                environment: Some(Lane::Staging),
                ..EndpointCreateParams::new(walk::API_ENDPOINT_NAME, walk::API_ENDPOINT_HOST)
            },
            Some(project.into()),
        )
        .await
        .expect("create the api endpoint");
    assert_eq!(created.kind, EndpointKind::Api);
    assert_eq!(created.header_names, vec!["X-Walk-Key"]);
    let everywhere = sa
        .endpoints()
        .update(
            created.id,
            &EndpointUpdateParams {
                environment: Some(None),
                ..Default::default()
            },
            Some(project.into()),
        )
        .await
        .expect("serve the api endpoint in every environment");
    assert_eq!(everywhere.environment, None);
    sa.endpoints()
        .delete(created.id, Some(project.into()))
        .await
        .expect("delete the api endpoint");
}

/// Complete the OAuth grant the way the MCP scenario harness does: follow
/// the provider's redirects by hand, and route the registered callback host
/// (a public name that does not reach a local stack) to the Control Plane
/// the walk talks to. These requests are the walk's own, not the SDK's, so
/// they go straight to the recorder or the replay rather than the proxy,
/// which cannot see into the provider's `https`.
async fn follow_authorization(w: &Walk, authorize_url: &str, return_url: &str) -> url::Url {
    let base = w.settings.base_api_url.clone();
    let mut next = authorize_url.to_string();
    for _ in 0..12 {
        let url = url::Url::parse(&next).expect("an absolute URL");
        if url.path() == "/v1/oauth/connections/callback" {
            next = format!("{base}{}?{}", url.path(), url.query().unwrap_or_default());
        }
        if next.starts_with(return_url) {
            return url::Url::parse(&next).expect("the return URL");
        }
        let mut headers = Vec::new();
        if next.starts_with(&base) {
            headers.push((
                "cookie".into(),
                format!("intro_cp_session={}", w.settings.cp_session),
            ));
        }
        let reply = w
            .backend
            .exchange(Exchange {
                method: "GET".into(),
                url: next.clone(),
                headers,
                body: Vec::new(),
            })
            .await;
        let location = reply
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("location"))
            .map(|(_, v)| v.clone());
        let location = match (location, reply.status) {
            (Some(location), _) => location,
            (None, 200) => continue_link(&next, &String::from_utf8_lossy(&reply.body)),
            (None, status) => {
                panic!("authorization stopped at {next} with {status} and no redirect")
            }
        };
        next = url::Url::parse(&next)
            .and_then(|u| u.join(&location))
            .expect("a redirect resolves")
            .to_string();
    }
    panic!("authorization did not reach the return URL within 12 redirects");
}

/// The MCP reference server's consent page is one "Continue" link to its
/// mock upstream IdP, whose page completes from a script that navigates to
/// its callback with a fixed code and the browser's user id; the walk's user
/// id is fixed too, so the grant is the same subject every run.
fn continue_link(at: &str, page: &str) -> String {
    let link = regex::Regex::new(r#"<a\s+href="([^"]+)"[^>]*class="btn-primary""#).expect("regex");
    if let Some(found) = link.captures(page) {
        return found[1].to_string();
    }
    let state = regex::Regex::new(r"searchParams\.set\('state',\s*'([^']+)'\)").expect("regex");
    let found = state
        .captures(page)
        .filter(|_| page.contains("/mock-upstream-idp/callback"))
        .unwrap_or_else(|| panic!("authorization stopped at {at}: a page with no continue link"));
    let mut callback = url::Url::parse(at)
        .and_then(|u| u.join("/mock-upstream-idp/callback"))
        .expect("the mock IdP's callback");
    callback
        .query_pairs_mut()
        .append_pair("state", &found[1])
        .append_pair("code", "mock-auth-code")
        .append_pair("userId", "sdk-walk-user");
    callback.to_string()
}
