//! `Recipe.validation` decodes into [`RecipeValidation`] and encodes back to
//! the Control Plane's JSON, nulls dropped. A status or severity this SDK has
//! not seen reads as `Other`.

use introspection_sdk::{
    Recipe, RecipeTrainingProvider, RecipeTrainingSpec, RecipeValidation,
    RecipeValidationDiagnostic, RecipeValidationSeverity, RecipeValidationSpan,
    RecipeValidationStatus,
};
use serde_json::{json, Value};

fn recipe(validation: Value) -> Value {
    json!({
        "id": "11111111-1111-7111-8111-111111111111",
        "org_id": "22222222-2222-7222-8222-222222222222",
        "project_id": "33333333-3333-7333-8333-333333333333",
        "repository_id": "44444444-4444-7444-8444-444444444444",
        "name": "hello-mcp",
        "slug": "hello-mcp-main-543b8db50a83",
        "git_ref": "main",
        "git_commit_sha": "543b8db50a83543b8db50a83543b8db50a83543b",
        "validation": validation,
        "created_by_member_id": "55555555-5555-7555-8555-555555555555",
        "created_at": "2026-10-28T10:18:40Z",
        "updated_at": "2026-10-28T10:18:42Z"
    })
}

#[test]
fn an_invalid_validation_decodes_its_diagnostics_and_round_trips() {
    let validation = json!({
        "status": "invalid",
        "validator_name": "introspection-recipe-check",
        "validator_version": "0.12.0",
        "checked_at": "2026-10-28T10:18:42.310504Z",
        "diagnostics": [
            {
                "code": "policy.parse",
                "severity": "error",
                "path": "policies/main.cedar",
                "span": {"line": 3, "column": 7},
                "message": "unexpected token `permit`",
                "help": "end the previous statement with `;`"
            },
            {
                "code": "mcp.unused",
                "severity": "warning",
                "path": "package.json",
                "message": "MCP server `echo` is declared but never called"
            }
        ]
    });
    let body = recipe(validation.clone());

    let recipe: Recipe = serde_json::from_value(body.clone()).unwrap();
    let decoded = recipe.validation.as_ref().unwrap();
    assert_eq!(
        decoded,
        &RecipeValidation {
            status: RecipeValidationStatus::Invalid,
            validator_name: Some("introspection-recipe-check".into()),
            validator_version: Some("0.12.0".into()),
            checked_at: Some("2026-10-28T10:18:42.310504Z".into()),
            error_message: None,
            diagnostics: vec![
                RecipeValidationDiagnostic {
                    code: "policy.parse".into(),
                    severity: RecipeValidationSeverity::Error,
                    path: "policies/main.cedar".into(),
                    span: Some(RecipeValidationSpan { line: 3, column: 7 }),
                    message: "unexpected token `permit`".into(),
                    help: Some("end the previous statement with `;`".into()),
                },
                RecipeValidationDiagnostic {
                    code: "mcp.unused".into(),
                    severity: RecipeValidationSeverity::Warning,
                    path: "package.json".into(),
                    span: None,
                    message: "MCP server `echo` is declared but never called".into(),
                    help: None,
                },
            ],
        }
    );

    assert_eq!(serde_json::to_value(&recipe).unwrap(), body);
}

#[test]
fn a_pending_validation_drops_its_nulls_and_keeps_empty_diagnostics() {
    let recipe: Recipe = serde_json::from_value(recipe(json!({
        "status": "pending",
        "validator_name": null,
        "validator_version": null,
        "checked_at": null,
        "error_message": null,
        "diagnostics": []
    })))
    .unwrap();
    assert_eq!(
        serde_json::to_value(recipe.validation.unwrap()).unwrap(),
        json!({"status": "pending", "diagnostics": []})
    );
}

#[test]
fn a_new_status_and_severity_read_as_other_and_encode_back() {
    let validation = json!({
        "status": "superseded",
        "diagnostics": [
            {"code": "x", "severity": "info", "path": "a", "message": "m"}
        ]
    });
    let decoded: RecipeValidation = serde_json::from_value(validation.clone()).unwrap();
    assert_eq!(
        decoded.status,
        RecipeValidationStatus::Other("superseded".into())
    );
    assert_eq!(
        decoded.diagnostics[0].severity,
        RecipeValidationSeverity::Other("info".into())
    );
    assert_eq!(serde_json::to_value(&decoded).unwrap(), validation);
}

#[test]
fn agents_and_issue_providers_decode_and_round_trip() {
    let mut body = recipe(json!({"status": "valid", "diagnostics": []}));
    body["agents"] = json!(["agent", "triage"]);
    body["issue_providers"] = json!(["linear"]);

    let decoded: Recipe = serde_json::from_value(body.clone()).unwrap();
    assert_eq!(
        decoded.agents.as_deref(),
        Some(&["agent".to_string(), "triage".to_string()][..])
    );
    assert_eq!(
        decoded.issue_providers.as_deref(),
        Some(&["linear".to_string()][..])
    );
    assert_eq!(serde_json::to_value(&decoded).unwrap(), body);
}

#[test]
fn an_unchecked_recipe_has_no_agents() {
    let mut body = recipe(json!({"status": "pending", "diagnostics": []}));
    body["agents"] = Value::Null;
    let decoded: Recipe = serde_json::from_value(body).unwrap();
    assert!(decoded.agents.is_none());
    assert!(decoded.issue_providers.is_none());
    assert!(decoded.training_specs.is_none());
}

#[test]
fn training_specs_decode_and_round_trip() {
    let mut body = recipe(json!({"status": "valid", "diagnostics": []}));
    body["training_specs"] = json!([
        {
            "path": "training/prompt-router.yaml",
            "name": "prompt-router",
            "agent": "router",
            "provider": "fireworks",
            "base_model": "accounts/fireworks/models/qwen3-8b",
            "method": "sft",
            "datasets": ["datasets/routes.jsonl"],
            "exclude": ["datasets/held-out.jsonl"]
        },
        {
            "path": "training/minimal.yaml",
            "name": "minimal",
            "datasets": [],
            "exclude": []
        }
    ]);

    let decoded: Recipe = serde_json::from_value(body.clone()).unwrap();
    assert_eq!(
        decoded.training_specs.as_deref(),
        Some(
            &[
                RecipeTrainingSpec {
                    path: "training/prompt-router.yaml".into(),
                    name: "prompt-router".into(),
                    agent: Some("router".into()),
                    provider: Some(RecipeTrainingProvider::Fireworks),
                    base_model: Some("accounts/fireworks/models/qwen3-8b".into()),
                    method: Some("sft".into()),
                    datasets: vec!["datasets/routes.jsonl".into()],
                    exclude: vec!["datasets/held-out.jsonl".into()],
                },
                RecipeTrainingSpec {
                    path: "training/minimal.yaml".into(),
                    name: "minimal".into(),
                    agent: None,
                    provider: None,
                    base_model: None,
                    method: None,
                    datasets: vec![],
                    exclude: vec![],
                },
            ][..]
        )
    );
    assert_eq!(serde_json::to_value(&decoded).unwrap(), body);
}

#[test]
fn a_training_spec_without_lists_or_nulls_and_a_new_provider_decodes() {
    let spec: RecipeTrainingSpec = serde_json::from_value(json!({
        "path": "training/x.yaml",
        "name": "x",
        "agent": null,
        "provider": "modal",
        "base_model": null,
        "method": null
    }))
    .unwrap();
    assert_eq!(
        spec.provider,
        Some(RecipeTrainingProvider::Unknown(json!("modal")))
    );
    assert!(spec.datasets.is_empty() && spec.exclude.is_empty());
    assert_eq!(
        serde_json::to_value(&spec).unwrap(),
        json!({
            "path": "training/x.yaml",
            "name": "x",
            "provider": "modal",
            "datasets": [],
            "exclude": []
        })
    );
    let tinker: RecipeTrainingProvider = serde_json::from_value(json!("tinker")).unwrap();
    assert_eq!(tinker, RecipeTrainingProvider::Tinker);
}
