//! Steps 0 to 4: the login's project, the service account, the hosted
//! repository and the recipe its push versions.

use std::time::Duration;

use futures::StreamExt as _;
use introspection_sdk::{
    service_account_token, ApplicationCreateParams, ApplicationIdpCreateParams,
    ApplicationIdpProvider, ApplicationListParams, ApplicationSecretCreateParams, ApplicationType,
    ApplicationUpdateParams, BranchesQuery, CommitsQuery, ContentsQuery, DisplayIdPrefixes,
    HostedRepositoryCreateParams, IntrospectionClient, PaginationParams, ProjectCreateParams,
    ProjectListParams, ProjectUpdateParams, Recipe, RecipeCreateParams, RecipeListParams,
    RecipeUpdateParams, RecipeValidationStatus, Repository, RepositoryAccessParams,
    RepositoryCreateParams, RepositoryListParams, RepositoryMergeCreate,
    RepositoryProvisioningStatus, RuntimeCreateParams, RuntimePeeringListParams,
    ServiceAccountTokenParams, TokenCreateParams,
};
use serde_json::json;
use uuid::Uuid;

use crate::steps::{expect_not_found, expect_refused, no_such_id};
use crate::support::{
    assert_stable, recordings_dir, settled, walk, walk_project_born, without, Creds, Mode,
    BOOTSTRAP_FILE,
};
use crate::{set, Walk};

/// Every scope a service-account application may hold that the walk uses.
pub const APPLICATION_SCOPES: [&str; 54] = [
    "projects:read",
    "repositories:read",
    "repositories:write",
    "repositories:delete",
    "recipes:read",
    "recipes:write",
    "runtimes:read",
    "runtimes:write",
    "experiments:read",
    "experiments:write",
    "tasks:read",
    "tasks:write",
    "tasks:delete",
    "tasks:eval",
    "tasks:exec",
    "files:read",
    "files:write",
    "files:delete",
    "conversations:read",
    "events:read",
    "metrics:read",
    "shares:read",
    "shares:write",
    "shares:delete",
    "connectors:read",
    "connectors:write",
    "connections:read",
    "connections:write",
    "connections:delete",
    "routines:read",
    "routines:write",
    "annotations:read",
    "approvals:read",
    "approvals:write",
    "images:read",
    "images:write",
    "api_keys:read",
    "api_keys:write",
    "api_keys:delete",
    "applications:read",
    "applications:write",
    "applications:delete",
    "credentials:read",
    "credentials:write",
    "credentials:delete",
    "endpoints:read",
    "endpoints:write",
    "endpoints:delete",
    "variables:read",
    "variables:write",
    "variables:delete",
    "judges:read",
    "judges:write",
    "telemetry:write",
];

pub async fn clean_slate(w: &mut Walk) {
    // Every run starts in a project of its own, created here on the login's
    // deployment and deleted by the teardown. A record run writes both ids
    // beside the recording, which is all replay needs to send the same calls.
    let owner = w.owner();
    let login_project = owner
        .projects()
        .get(w.settings.bootstrap_project_id.as_str())
        .await
        .expect("read the login's project");
    // A run that crashed before its teardown left its project behind; one
    // still running is younger than the cutoff. Measured from this run's own
    // slug, so replay decides as the recording did.
    let now =
        walk_project_born(&w.settings.project_slug).expect("the walk's own slug carries its time");
    let projects = owner
        .projects()
        .list(&ProjectListParams::default())
        .collect_all(0)
        .await
        .expect("list projects");
    for stale in projects {
        let born = stale.slug.as_deref().and_then(walk_project_born);
        if born.is_some_and(|born| now.saturating_sub(born) > walk::STALE_AFTER_SECONDS) {
            owner
                .projects()
                .delete(stale.id)
                .await
                .expect("delete a crashed run's project");
        }
    }
    let project = owner
        .projects()
        .create(&ProjectCreateParams {
            slug: Some(w.settings.project_slug.clone()),
            ..ProjectCreateParams::new(walk::PROJECT_NAME, login_project.deployment_id)
        })
        .await
        .expect("create the walk's project");
    if w.mode == Mode::Record {
        std::fs::create_dir_all(recordings_dir()).expect("create the recordings directory");
        std::fs::write(
            recordings_dir().join(BOOTSTRAP_FILE),
            json!({ "project_id": login_project.id, "project_slug": w.settings.project_slug })
                .to_string()
                + "\n",
        )
        .expect("write bootstrap.json");
    }
    w.login_project = Some(login_project);
    // The owner's Data Plane token for the project: it carries `git:push`,
    // which no service account can, and the member-only Data Plane writes.
    let minted = owner
        .tokens()
        .create(&TokenCreateParams {
            expires_hours: Some(24),
            ..TokenCreateParams::new(project.id)
        })
        .await
        .expect("mint the owner's Data Plane token");
    assert_eq!(minted.project_id, project.id);
    w.member = Some(Creds {
        base_api_url: w.settings.base_api_url.clone(),
        dp_url: w.settings.dp_url.clone(),
        token: minted.access_token,
        cp_session: None,
    });
    w.original_description = project.description.clone();
    w.project = Some(project);
}

pub async fn project(w: &mut Walk) {
    let owner = w.owner();
    let project = set(&w.project, "the project").clone();
    // The slug is new on every live run.
    assert_project_defaults(&project);
    assert_stable!(without(&project, &["display_id_prefixes", "connection_integrations", "previous_slugs"]), { ".slug" => "[per run]" }, @r#"
    {
      "created_by_member_id": "[uuid]",
      "deployment_id": "[uuid]",
      "id": "[uuid]",
      "name": "SDK end-to-end walk",
      "org_id": "[uuid]",
      "slug": "[per run]"
    }
    "#);
    let read = owner
        .projects()
        .get(project.id)
        .await
        .expect("read the project");
    assert_eq!(read.id, project.id);
    let listed = owner
        .projects()
        .list(&ProjectListParams::default())
        .collect_all(0)
        .await
        .expect("list projects");
    assert!(listed.iter().any(|p| p.id == project.id));
    peerings(&owner, project.id).await;

    // projects:write is in no SDK credential's scope but the owner's.
    let updated = owner
        .projects()
        .update(
            project.id,
            &ProjectUpdateParams {
                description: Some("The SDK end-to-end walk ran here".into()),
                ..Default::default()
            },
        )
        .await
        .expect("update the project");
    assert_eq!(
        updated.description.as_deref(),
        Some("The SDK end-to-end walk ran here")
    );
    // A PATCH with only nulls is "no fields to update", so a project that
    // had no description gets an empty one back.
    let original = w.original_description.clone().unwrap_or_default();
    let restored = owner
        .projects()
        .update(
            project.id,
            &ProjectUpdateParams {
                description: Some(original.clone()),
                ..Default::default()
            },
        )
        .await
        .expect("restore the description");
    assert_eq!(restored.description.unwrap_or_default(), original);

    // A sibling is created and deleted while the walk's project is in use.
    let sibling = owner
        .projects()
        .create(&ProjectCreateParams {
            slug: Some(format!(
                "{}{}",
                project.slug.clone().unwrap_or_default(),
                walk::SIBLING_SUFFIX
            )),
            ..ProjectCreateParams::new(format!("{} (walk)", project.name), project.deployment_id)
        })
        .await
        .expect("create a sibling project");
    assert_eq!(sibling.deployment_id, project.deployment_id);
    assert_project_defaults(&sibling);
    assert_stable!(without(&sibling, &["display_id_prefixes", "connection_integrations", "previous_slugs"]), { ".slug" => "[per run]" }, @r#"
    {
      "created_by_member_id": "[uuid]",
      "deployment_id": "[uuid]",
      "id": "[uuid]",
      "name": "SDK end-to-end walk (walk)",
      "org_id": "[uuid]",
      "slug": "[per run]"
    }
    "#);
    owner
        .projects()
        .delete(sibling.id)
        .await
        .expect("delete the sibling");
    expect_not_found(owner.projects().get(sibling.id).await);
}

/// A project created without prefixes or connection integrations carries
/// the defaults, and one never renamed has no previous slugs; a server that
/// predates any of them sends none.
fn assert_project_defaults(project: &introspection_sdk::Project) {
    assert!(project.previous_slugs.as_ref().is_none_or(Vec::is_empty));
    assert!(project
        .connection_integrations
        .as_ref()
        .is_none_or(Vec::is_empty));
    if let Some(prefixes) = &project.display_id_prefixes {
        let expected = DisplayIdPrefixes {
            issue: Some("I".into()),
            report: Some("R".into()),
            observation: Some("F".into()),
            task: Some("T".into()),
        };
        assert_eq!(prefixes, &expected);
    }
}

/// The walk's project offers no runtime peering and is granted none.
async fn peerings(owner: &IntrospectionClient, project: Uuid) {
    let peerings = owner
        .projects()
        .peerings
        .list(project, &RuntimePeeringListParams::default())
        .collect_all(0)
        .await
        .expect("list the project's peerings");
    assert!(peerings.is_empty());
    expect_refused(
        owner.projects().peerings.get(project, no_such_id()).await,
        404,
    );
}

pub async fn application(w: &mut Walk) {
    let owner = w.owner();
    let project = w.project_id();
    let application = owner
        .applications()
        .create(
            &ApplicationCreateParams {
                name: walk::APPLICATION_NAME.into(),
                application_type: ApplicationType::ServiceAccount,
                environment: None,
                redirect_uris: None,
                allowed_origins: None,
                allowed_scopes: Some(APPLICATION_SCOPES.iter().map(|s| s.to_string()).collect()),
                agent_member_id: None,
            },
            Some(project.into()),
        )
        .await
        .expect("create the service account");
    assert_eq!(application.allowed_scopes, APPLICATION_SCOPES);
    assert_stable!(application, { ".allowed_scopes" => "[APPLICATION_SCOPES]" }, @r#"
    {
      "agent_member_id": "[uuid]",
      "allowed_grants": [
        "client_credentials"
      ],
      "allowed_origins": [],
      "allowed_scopes": "[APPLICATION_SCOPES]",
      "application_type": "service_account",
      "assertion_profile": "typed",
      "client_id": "[redacted]",
      "created_at": "[timestamp]",
      "created_by_member_id": "[uuid]",
      "environment": "production",
      "id": "[uuid]",
      "name": "sdk-coverage-walk",
      "org_id": "[uuid]",
      "project_id": "[uuid]",
      "redirect_uris": [],
      "updated_at": "[timestamp]"
    }
    "#);

    let secrets = &owner.applications().secrets;
    let first = secrets
        .create(
            application.id,
            &ApplicationSecretCreateParams {
                name: Some("first".into()),
            },
        )
        .await
        .expect("create a secret");
    let plaintext = first
        .secret
        .clone()
        .expect("the plaintext is returned once");
    let minted = service_account_token(
        ServiceAccountTokenParams::builder()
            .client_id(application.client_id.clone())
            .client_secret(plaintext.expose())
            .project(project.to_string())
            .base_api_url(w.settings.base_api_url.clone())
            .build()
            .expect("token params"),
    )
    .await
    .expect("mint the service account's token");
    let dp_url = minted
        .dp_url
        .clone()
        .expect("the token response names the Data Plane");
    w.sa = Some(Creds {
        base_api_url: w.settings.base_api_url.clone(),
        dp_url: Some(dp_url),
        token: minted.access_token.clone(),
        cp_session: None,
    });

    let listed = owner
        .applications()
        .list(&ApplicationListParams {
            project: Some(project.into()),
            ..Default::default()
        })
        .collect_all(0)
        .await
        .expect("list applications");
    assert!(listed.iter().any(|a| a.id == application.id));
    let read = owner
        .applications()
        .get(application.id, Some(project.into()))
        .await
        .expect("read the application");
    assert_eq!(read.client_id, application.client_id);
    let renamed = owner
        .applications()
        .update(
            application.id,
            &ApplicationUpdateParams {
                name: Some(format!("{}-renamed", walk::APPLICATION_NAME)),
                ..Default::default()
            },
            Some(project.into()),
        )
        .await
        .expect("rename the application");
    assert_eq!(renamed.name, format!("{}-renamed", walk::APPLICATION_NAME));

    rotate(w, application.id, first.id).await;
    keys_and_idps(w, application.id).await;
    w.application = Some(application);
}

/// A signing key added and revoked. A server-credentials application
/// attaches no identity provider, so the attach is refused and an unknown
/// provider is not found.
async fn keys_and_idps(w: &Walk, application: Uuid) {
    let owner = w.owner();
    let keys = &owner.applications().keys;
    let added = keys.create(application).await.expect("add a signing key");
    let listed = keys.list(application).await.expect("list signing keys");
    assert!(listed
        .iter()
        .any(|k| k.id == added.id && k.kid == added.kid));
    keys.delete(application, added.id)
        .await
        .expect("revoke the signing key");

    let idps = &owner.applications().idps;
    let listed = idps
        .list(application, &PaginationParams::default())
        .collect_all(0)
        .await
        .expect("list identity providers");
    assert!(listed.is_empty());
    let params = ApplicationIdpCreateParams {
        idp_provider: Some(ApplicationIdpProvider::Generic),
        issuer: Some(walk::IDP_ISSUER.into()),
        ..Default::default()
    };
    // A service account signs nobody in, so it refuses an identity provider;
    // a federated application takes one, checked by its issuer.
    expect_refused(idps.create(application, &params).await, 400);
    expect_refused(idps.delete(application, no_such_id()).await, 404);
    let project = w.project_id();
    let federated = owner
        .applications()
        .create(
            &ApplicationCreateParams::new(
                format!("{}-federated", walk::APPLICATION_NAME),
                ApplicationType::Jwks,
            ),
            Some(project.into()),
        )
        .await
        .expect("create a federated application");
    let idp = idps
        .create(federated.id, &params)
        .await
        .expect("attach an identity provider");
    assert_eq!(idp.issuer, walk::IDP_ISSUER);
    let listed = idps
        .list(federated.id, &PaginationParams::default())
        .collect_all(0)
        .await
        .expect("list the federated application's identity providers");
    assert_eq!(listed.iter().map(|i| i.id).collect::<Vec<_>>(), [idp.id]);
    idps.delete(federated.id, idp.id)
        .await
        .expect("remove the identity provider");
    owner
        .applications()
        .delete(federated.id, Some(project.into()))
        .await
        .expect("delete the federated application");
}

/// Rotate: a second secret, then the first revoked.
async fn rotate(w: &Walk, application: Uuid, first: Uuid) {
    let owner = w.owner();
    let secrets = &owner.applications().secrets;
    let second = secrets
        .create(
            application,
            &ApplicationSecretCreateParams {
                name: Some("second".into()),
            },
        )
        .await
        .expect("create a second secret");
    let listed = secrets
        .list(application, &PaginationParams::default())
        .collect_all(0)
        .await
        .expect("list secrets");
    assert_stable!(listed, { "[].secret" => "[omitted]" }, @r#"
    [
      {
        "application_id": "[uuid]",
        "created_at": "[timestamp]",
        "created_by_member_id": "[uuid]",
        "id": "[uuid]",
        "name": "second",
        "org_id": "[uuid]",
        "secret_prefix": "[redacted]",
        "secret_suffix": "[redacted]",
        "status": "active",
        "updated_at": "[timestamp]"
      },
      {
        "application_id": "[uuid]",
        "created_at": "[timestamp]",
        "created_by_member_id": "[uuid]",
        "id": "[uuid]",
        "name": "first",
        "org_id": "[uuid]",
        "secret_prefix": "[redacted]",
        "secret_suffix": "[redacted]",
        "status": "active",
        "updated_at": "[timestamp]"
      }
    ]
    "#);
    secrets
        .delete(application, first, None)
        .await
        .expect("revoke the first secret");
    assert_ne!(second.id, first);
}

pub async fn repository(w: &mut Walk) {
    let sa = w.sa();
    let quiet = w.sa_quiet();
    let project = w.project_id();
    let created = sa
        .repositories()
        .create(
            project,
            &RepositoryCreateParams::Hosted(HostedRepositoryCreateParams {
                slug: walk::RECIPE_SLUG.into(),
                default_branch: Some("main".into()),
                seed_template: None,
            }),
        )
        .await
        .expect("create the hosted repository");
    assert!(
        created.url.is_some(),
        "the credential-free Git transport URL"
    );
    assert_stable!(created, @r#"
    {
      "created_at": "[timestamp]",
      "default_branch": "main",
      "id": "[uuid]",
      "is_recipe_source": false,
      "name": "hello-mcp",
      "project_id": "[uuid]",
      "provider": "introspection",
      "provisioning_status": "pending",
      "seed_template": "template-starter",
      "slug": "hello-mcp",
      "url": "[url]"
    }
    "#);

    // Provisioning seeds the hosted copy with the deployment's template; that
    // first push pins a recipe, and a runtime made from it registers the
    // group's slug, which lets the next push version the group.
    let repository = settled(
        w.mode,
        "hosted repository",
        Duration::from_secs(180),
        || sa.repositories().get(created.id, project),
        || quiet.repositories().get(created.id, project),
        |r: &Repository| {
            matches!(
                r.provisioning_status,
                RepositoryProvisioningStatus::Ready | RepositoryProvisioningStatus::Failed
            )
        },
    )
    .await;
    assert_eq!(
        repository.provisioning_status,
        RepositoryProvisioningStatus::Ready
    );
    let seeded = settled(
        w.mode,
        "seed recipe",
        Duration::from_secs(180),
        || recipes(&sa, project),
        || recipes(&quiet, project),
        |rows: &Vec<Recipe>| rows.iter().any(|r| r.repository_id == repository.id),
    )
    .await;
    let seed = seeded
        .iter()
        .find(|r| r.repository_id == repository.id)
        .expect("the seed recipe");
    let seed_runtime = sa
        .runtimes()
        .create(&RuntimeCreateParams {
            slug: Some(walk::RUNTIME_SLUG.into()),
            ..RuntimeCreateParams::new(project, seed.id, walk::RUNTIME_SLUG)
        })
        .await
        .expect("create the seed runtime");
    assert_eq!(seed_runtime.slug, walk::RUNTIME_SLUG);

    if w.mode != Mode::Replay {
        let member = set(&w.member, "the member token");
        crate::steps::push_recipe(
            &w.settings,
            created.url.as_deref().expect("a URL"),
            &member.token,
        );
    }

    let listed = sa
        .repositories()
        .list(&RepositoryListParams {
            project: Some(project.into()),
            slug: Some(walk::RECIPE_SLUG.into()),
            ..Default::default()
        })
        .await
        .expect("list repositories");
    assert!(listed.iter().any(|r| r.id == repository.id));
    w.repository = Some(repository);
}

pub async fn recipes(
    client: &IntrospectionClient,
    project: Uuid,
) -> introspection_sdk::api::ApiResult<Vec<Recipe>> {
    client
        .recipes()
        .list(&RecipeListParams {
            project: Some(project.into()),
            ..Default::default()
        })
        .collect_all(0)
        .await
}

/// The hosted repository through the Data Plane: its head commit, its
/// branches and its contents at that commit.
async fn repository_reads(w: &Walk) -> String {
    let sa = w.sa();
    let repository = set(&w.repository, "the repository").id;
    let mut commits = sa
        .repositories()
        .commits(
            repository,
            &CommitsQuery {
                sha: Some("main".into()),
                ..Default::default()
            },
        )
        .expect("a commits paginator");
    let page = commits
        .next_page()
        .await
        .expect("list commits")
        .expect("a page");
    let head = page
        .records
        .first()
        .expect("a commit on the hosted main")
        .sha
        .clone();
    let detail = sa
        .repositories()
        .commit(repository, &head)
        .await
        .expect("read the commit");
    assert_eq!(detail.commit.sha, head);
    let branches = sa
        .repositories()
        .branches(repository, &BranchesQuery::default())
        .expect("a branches paginator")
        .next_page()
        .await
        .expect("list branches")
        .expect("a page");
    assert!(branches.records.iter().any(|b| b.name == "main"));
    let at_head = ContentsQuery {
        r#ref: Some(head.clone()),
        ..Default::default()
    };
    let entry = sa
        .repositories()
        .contents(repository)
        .get("agents/scripted.yaml", &at_head)
        .await
        .expect("read a file");
    let introspection_sdk::RepositoryContent::File(entry) = entry else {
        panic!("agents/scripted.yaml reads as a directory");
    };
    assert_eq!(entry.path, "agents/scripted.yaml");
    let mut root = sa
        .repositories()
        .contents(repository)
        .list(&at_head)
        .expect("a contents paginator");
    let root = root
        .next_page()
        .await
        .expect("list the root")
        .expect("a page");
    assert!(root.records.iter().any(|e| e.path == "judges"));
    // `main` already holds its own head, so the merge changes nothing.
    let merged = sa
        .repositories()
        .merge(
            repository,
            &RepositoryMergeCreate {
                base: "main".into(),
                head: head.clone(),
                commit_message: None,
            },
        )
        .await
        .expect("merge main's head into main");
    assert!(merged.is_none(), "base already contains head: {merged:?}");
    // Only a runner's session holds a Runtime grant to mint against.
    expect_refused(
        sa.repositories()
            .access_token(repository, &RepositoryAccessParams::default())
            .await,
        403,
    );
    head
}

pub async fn recipe(w: &mut Walk) {
    let sa = w.sa();
    let quiet = w.sa_quiet();
    let project = w.project_id();
    let head = repository_reads(w).await;
    let repository = set(&w.repository, "the repository").id;
    // The recipe row can appear before validation finishes.
    let versioned = settled(
        w.mode,
        "push-versioned recipe validation",
        Duration::from_secs(180),
        || recipes(&sa, project),
        || recipes(&quiet, project),
        |rows: &Vec<Recipe>| {
            rows.iter()
                .find(|recipe| recipe.git_commit_sha == head)
                .and_then(|recipe| recipe.validation.as_ref())
                .is_some_and(|validation| validation.status != RecipeValidationStatus::Pending)
        },
    )
    .await;
    let recipe = versioned
        .into_iter()
        .find(|r| r.git_commit_sha == head)
        .expect("the push-versioned recipe");
    // The slug ends in the first 12 characters of the template repository's
    // commit, which moves with that repository; the text before it is pinned.
    let slug = recipe.slug.replace(&head[..12], "[sha]");
    // What the recipe's description, agents, issue providers and training
    // specs are follows the template repository, and a server that predates
    // the last three sends none of them.
    assert_stable!(without(&recipe, &["agents", "issue_providers", "training_specs"]), { ".slug" => slug, ".description" => "[template's]" }, @r#"
    {
      "created_at": "[timestamp]",
      "created_by_member_id": "[uuid]",
      "description": "[template's]",
      "git_commit_sha": "[sha]",
      "git_ref": "main",
      "id": "[uuid]",
      "mcp_servers": [
        {
          "id": "[redacted]",
          "required": true,
          "tools": {
            "exclude": [],
            "include": [
              "echo"
            ]
          }
        }
      ],
      "name": "hello-mcp",
      "org_id": "[uuid]",
      "project_id": "[uuid]",
      "repository_id": "[uuid]",
      "slug": "hello-mcp-production-main-[sha]",
      "sub_path": ".",
      "updated_at": "[timestamp]",
      "validation": {
        "checked_at": "[timestamp]",
        "diagnostics": [],
        "status": "valid",
        "validator_name": "introspection-recipe-check",
        "validator_version": "[version]"
      }
    }
    "#);

    // A second pin of the same commit under the walk's own name: a sibling
    // of the push's row, not the same one.
    let pinned = sa
        .recipes()
        .create(&RecipeCreateParams {
            repository_id: Some(repository),
            git_ref: Some("main".into()),
            git_commit_sha: Some(head.clone()),
            ..RecipeCreateParams::new(project, "hello-mcp (walk pin)")
        })
        .await
        .expect("pin the commit");
    assert_eq!(pinned.git_commit_sha, head);
    assert_ne!(pinned.id, recipe.id);
    // Deleting a recipe a runtime serves stops `/run`, and the runtime
    // group's removal takes the walk's recipes with it, so the delete gets a
    // pin of its own.
    let discard = sa
        .recipes()
        .create(&RecipeCreateParams {
            repository_id: Some(repository),
            git_ref: Some("main".into()),
            git_commit_sha: Some(head.clone()),
            ..RecipeCreateParams::new(project, "hello-mcp (walk discard)")
        })
        .await
        .expect("pin the commit to discard");
    // `recipes:delete` is the owner's; the service account does not hold it.
    w.owner()
        .recipes()
        .delete(discard.id, Some(project.into()))
        .await
        .expect("delete the discarded pin");
    expect_not_found(sa.recipes().get(discard.id, Some(project.into())).await);
    recipe_reads(w, &recipe).await;
    w.recipe = Some(recipe);
    w.pinned_recipe = Some(pinned);
}

/// Read, list and describe the push's recipe.
async fn recipe_reads(w: &Walk, recipe: &Recipe) {
    let sa = w.sa();
    let project = w.project_id();
    let read = sa
        .recipes()
        .get(recipe.id, Some(project.into()))
        .await
        .expect("read the recipe");
    assert_eq!(read.slug, recipe.slug);
    let mut seen = false;
    let mut listed = sa.recipes().list(&RecipeListParams {
        project: Some(project.into()),
        ..Default::default()
    });
    while let Some(item) = listed.next().await {
        seen |= item.expect("list recipes").id == recipe.id;
    }
    assert!(seen);
    let updated = sa
        .recipes()
        .update(
            recipe.id,
            &RecipeUpdateParams {
                description: Some("The walk's recipe".into()),
                ..Default::default()
            },
            None,
        )
        .await
        .expect("describe the recipe");
    assert_eq!(updated.description.as_deref(), Some("The walk's recipe"));
}
