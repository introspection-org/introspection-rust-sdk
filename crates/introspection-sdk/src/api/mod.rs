//! REST API surface for the Introspection Data Plane (`/v1/tasks`,
//! `/v1/files`, `/v1/shares`).
//!
//! Runner-bound resource namespaces mirror the REST API's own grouping:
//!
//! - [`Tasks`] — task lifecycle (list / create / update / archive / delete)
//!   with nested [`TaskRuns`] and a cursor-style [`Tasks::start_prompt`]
//!   sugar that returns a [`RunHandle`].
//! - [`Files`] — OpenAI-style upload / download / list, plus a nested
//!   [`FileVersions`] namespace.
//! - [`Shares`] — read-sharing grants for files and conversations.
//! - [`Conversations`] — telemetry reads with nested [`ConversationItems`]
//!   for opaque-cursor item list/detail reads. Summary reads return a compact
//!   [`Conversation`] resource; item reads return OTel GenAI spans
//!   ([`GenAiSpan`]).
//!
//! These, with [`crate::Routines`] and
//! [`crate::MemberConnections`], make up [`crate::DataPlaneResources`], which both
//! [`crate::IntrospectionClient`] and [`crate::Runner`] implement.
//!
//! Everything maps 1:1 to existing DP routes; no new HTTP surface area.
//! Auth reuses the same `INTROSPECTION_TOKEN` bearer used by the OTLP
//! exporter — the SDK is shape-agnostic about API key (`intro_…`) vs
//! short-lived DP JWT.
//!
//! # Configuration
//!
//! Two independent base URLs, with their own env vars and defaults:
//!
//! | Surface | Env var | Default | Config field |
//! | --- | --- | --- | --- |
//! | OTLP collector | `INTROSPECTION_BASE_OTEL_URL` | `https://otel.introspection.dev` | `IntrospectionLogs::builder().base_otel_url(...)` / `SpanProcessorAdvancedOptions::base_otel_url` |
//! | DP REST API | `INTROSPECTION_BASE_API_URL` | `https://api.introspection.dev` | [`AdvancedOptions::base_api_url`] |
//!
//! [`AdvancedOptions::base_api_url`]: crate::AdvancedOptions::base_api_url
//!
//! # Quick start — cursor-style tasks
//!
//! ```rust,no_run
//! use futures::StreamExt;
//! use introspection_sdk::{ClientConfig, IntrospectionClient, RunRequest};
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let client = IntrospectionClient::new(ClientConfig::default())?;
//! let runtime = std::env::var("INTROSPECTION_RUNTIME").unwrap_or_else(|_| "customer-agent".into());
//!
//! // Open a runner against the runtime; spawn a task and stream its run.
//! let runner = client.runtime(&runtime).await?.run(RunRequest::default()).await?;
//! let run = runner.tasks().start_prompt("Summarize this repo").await?;
//! let stream = run.stream().await?;
//! tokio::pin!(stream);
//! while let Some(event) = stream.next().await {
//!     // Typed AG-UI events — branch on the variant.
//!     if let introspection_sdk::AgUiEvent::TextMessageContent(e) = event? {
//!         print!("{}", e.delta);
//!     }
//! }
//!
//! // Or collect text frames into a single string:
//! let run = runner.tasks().start_prompt("Say hi").await?;
//! let text = run.text().await?;
//! println!("{text}");
//! # Ok(()) }
//! ```
//!
//! # Quick start — files
//!
//! ```rust,no_run
//! use introspection_sdk::{
//!     ClientConfig, FileCreateText, FileUpload, FileType, IntrospectionClient, RunRequest,
//! };
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let client = IntrospectionClient::new(ClientConfig::default())?;
//! let runtime = std::env::var("INTROSPECTION_RUNTIME").unwrap_or_else(|_| "customer-agent".into());
//! let runner = client.runtime(&runtime).await?.run(RunRequest::default()).await?;
//!
//! // Multipart upload from a local path.
//! let file = runner.files().upload(
//!     FileUpload::from_path("input.jsonl").with_file_type(FileType::Upload),
//! ).await?;
//!
//! // JSON text/markdown upload by content.
//! let note = runner.files().create_text(&FileCreateText {
//!     name: "notes.md".into(),
//!     content: "# Hello".into(),
//!     mime_type: Some("text/markdown".into()),
//!     ..Default::default()
//! }).await?;
//!
//! // Download into memory.
//! let bytes = runner.files().download(&file.id.to_string()).await?;
//! # let _ = (note, bytes); Ok(()) }
//! ```
//!
//! # Route map
//!
//! | DP route | Rust call |
//! | --- | --- |
//! | `GET    /v1/tasks` | [`Tasks::list`] *(paginator: stream or `next_page`)* |
//! | `POST   /v1/tasks` | [`Tasks::create`] / [`Tasks::start`] / [`Tasks::start_prompt`] |
//! | `GET    /v1/tasks/{id}` | [`Tasks::get`] |
//! | `PATCH  /v1/tasks/{id}` | [`Tasks::update`] |
//! | `DELETE /v1/tasks/{id}` | [`Tasks::delete`] *(403 on dashboard keys)* |
//! | `POST   /v1/tasks/{id}/archive` | [`Tasks::archive`] |
//! | `POST   /v1/tasks/{id}/unarchive` | [`Tasks::unarchive`] |
//! | `POST   /v1/tasks/{id}/runs` | [`TaskRuns::create`] / [`TaskRuns::resume`] |
//! | `GET    /v1/tasks/{id}/runs/{rid}` | [`TaskRuns::get`] |
//! | `POST   /v1/tasks/{id}/runs/{rid}/cancel` | [`TaskRuns::cancel`] / [`TaskRuns::cancel_with`] |
//! | `GET    /v1/tasks/{id}/runs/{rid}/stream` | [`TaskRuns::stream`] |
//! | `POST   /v1/tasks/{id}/commands` | [`TaskCommands::create`] |
//! | `GET    /v1/tasks/{id}/commands` *(paginated)* | [`TaskCommands::list`] |
//! | `GET    /v1/tasks/{id}/commands/{cid}` | [`TaskCommands::get`] |
//! | `GET    /v1/files` | [`Files::list`] *(paginator: stream or `next_page`)* |
//! | `POST   /v1/files` (multipart) | [`Files::upload`] |
//! | `POST   /v1/files` (json) | [`Files::create_text`] |
//! | `GET    /v1/files/{id}` | [`Files::get`] |
//! | `PATCH  /v1/files/{id}` | [`Files::update`] |
//! | `DELETE /v1/files/{id}` | [`Files::delete`] |
//! | `GET    /v1/files/{id}/content` | [`Files::download`] / [`Files::download_stream`] |
//! | `GET    /v1/files/{id}/versions` *(paginated)* | [`FileVersions::list`] |
//! | `POST   /v1/files/{id}/versions` | [`FileVersions::create`] |
//! | `GET    /v1/files/{id}/versions/{vid}` | [`FileVersions::get`] |
//! | `GET    /v1/shares` | [`Shares::list`] |
//! | `POST   /v1/shares` | [`Shares::create`] |
//! | `GET    /v1/shares/{id}` | [`Shares::get`] |
//! | `PATCH  /v1/shares/{id}` | [`Shares::update`] |
//! | `DELETE /v1/shares/{id}` | [`Shares::delete`] |
//! | `GET /v1/conversations/{id}/export` | [`Conversations::export_resumable`] *(resume cursor)* / [`Conversations::export_stream`] |
//! | `GET /v1/conversations/{id}/items` | [`ConversationItems::list`] *(stream or `next_page`)* |
//! | `GET /v1/conversations/{id}/items/{item_id}` | [`ConversationItems::get`] |
//!
//! # Streaming
//!
//! [`TaskRuns::stream`] returns `impl Stream<Item = `[`ApiResult`]`<`[`Event`]`>>`,
//! where [`Event`] is the typed AG-UI protocol event (see [`crate::agui`]).
//! The stream yields only protocol events — transport frames (`heartbeat`,
//! `done`, `result`) are handled internally — so callers branch on the
//! [`Event`] variant directly. An unrecognised future event `type`, or a
//! frame that does not satisfy its type's `@ag-ui/core` schema, surfaces as
//! [`Event::Unknown`] rather than failing the stream.
//! [`RunHandle::text`] is a convenience that concatenates the `delta` of
//! [`Event::TextMessageContent`] events into a single string.
//!
//! The stream also resumes **transparently** across a mid-turn disconnect
//! (gateway idle-timeout, load-balancer recycle, network blip): it re-attaches
//! with the SSE-standard `Last-Event-ID` so the server replays the frames the
//! client missed, yielding one gap-free [`Event`] sequence (INT-252, see
//! [`resumable`]). Readiness folds in the same way — a not-yet-attachable run
//! answers with `429` + `Retry-After`, honoured as a backoff floor and retried
//! until the recovery window runs out ([`IntrospectionAPIError::RunNotReady`]).
//! A `410` ends the stream with
//! [`IntrospectionAPIError::StreamHistoryUnavailable`]. Use
//! [`TaskRuns::stream_with`] to tune the recovery bounds, start from a cursor,
//! or opt into an `introspection.reconnect` `CUSTOM` event on each reconnect.
//!
//! [`TaskRuns::stream_frames`] yields the same events, each with the SSE frame
//! (`id` / `event` / `data`) it came from. The raw frame layer
//! ([`parse_sse_response`] / [`crate::SseEvent`]) remains available for
//! advanced callers who want the untyped wire shape without recovery.
//!
//! [`Event`]: crate::agui::Event
//! [`Event::Unknown`]: crate::agui::Event::Unknown
//! [`Event::TextMessageContent`]: crate::agui::Event::TextMessageContent
//! [`TaskRuns::stream_with`]: tasks::TaskRuns::stream_with
//! [`TaskRuns::stream_frames`]: tasks::TaskRuns::stream_frames
//!
//! # Errors
//!
//! Every method on `tasks` / `files` / `shares` returns [`ApiResult<T>`], i.e.
//! `Result<T, `[`IntrospectionAPIError`]`>`. The error enum has variants
//! for HTTP failures (status / code / request id / parsed body), transport
//! failures, decode failures, invalid configuration, and local I/O during
//! uploads. The existing OTLP `track` / `feedback` / `identify` paths keep
//! returning [`crate::IntrospectionError`].
//!
//! [`RunHandle::text`]: tasks::RunHandle::text

#[cfg(feature = "arrow")]
pub mod arrow;
pub mod backoff;
pub mod conversation_items;
pub(crate) mod encoding;
pub mod error;
pub mod files;
pub mod genai_span;
pub mod http;
pub mod paginator;
pub mod resumable;
// Generated wire types mirroring the Data Plane OpenAPI schema; their size and
// shape follow the schema, not hand-written logic, so the complexity ratchet
// in clippy.toml does not apply to them.
#[allow(
    clippy::cognitive_complexity,
    clippy::too_many_lines,
    clippy::too_many_arguments,
    clippy::excessive_nesting
)]
pub mod schemas;
pub mod shares;
pub mod sse;
pub mod tasks;
pub mod telemetry;

#[cfg(feature = "arrow")]
pub use arrow::{ArrowPage, ARROW_STREAM_ACCEPT};
pub use conversation_items::{ConversationItemPaginator, ConversationItems};
pub use error::{ApiResult, IntrospectionAPIError};
pub use files::{FileUpload, FileVersions, Files, UploadSource};
pub use genai_span::{
    GenAiAgent, GenAiAttributes, GenAiInput, GenAiOutput, GenAiRequest, GenAiResponse, GenAiSpan,
    GenAiSpanList, GenAiTool, GenAiToolCall, GenAiUsage, IdRef, IntrospectionAgent,
    IntrospectionAttributes, IntrospectionHistory, IntrospectionIngest, IntrospectionInvocation,
    IntrospectionNewMessages, IntrospectionProxy, IntrospectionRecipe, IntrospectionRun,
    IntrospectionRuntime, IntrospectionStoredHistory, IntrospectionTask, NameRef, SpanAttributes,
    SpanStatus, TokenCount,
};
pub use http::{HttpClient, HttpConfig};
pub use paginator::Paginator;
pub use resumable::{stream_resumable, stream_resumable_frames, RunFrame, StreamOptions};
pub use schemas::{
    AgentInfo, AnnotationEvent, AnnotationPayload, ApiKey, ApiKeyCapability, ApiKeyCreateParams,
    ApiKeyCreated, ApiKeyDeleteParams, ApiKeyListParams, ApiKeyStatus, ApiKeyUpdateParams,
    Application, ApplicationCreateParams, ApplicationGrant, ApplicationIdp,
    ApplicationIdpCreateParams, ApplicationIdpGrantProfile, ApplicationIdpProvider,
    ApplicationIdpStatus, ApplicationKey, ApplicationListParams, ApplicationSecret,
    ApplicationSecretCreateParams, ApplicationSecretStatus, ApplicationType,
    ApplicationUpdateParams, Arm, AssertionProfile, BranchesQuery, Browser, BusinessMemberCreate,
    ClientRegistrationMethod, ClusteringRunEvent, ClusteringRunPayload, CommitsQuery, ConnectPage,
    ConnectionAuthorizationPending, ConnectionBrokerSubjectType, ConnectionMissionConstraints,
    ConnectionOwner, ConnectionStatus, ConnectionSubjectType, ConnectionToken,
    ConnectionTokenParams, ConnectionTokenResult, Connector, ConnectorApp, ConnectorAppListParams,
    ConnectorAuthMode, ConnectorAuthorization, ConnectorAuthorizeBinding, ConnectorAuthorizeParams,
    ConnectorCreateParams, ConnectorCustomAppSearchParams, ConnectorListParams,
    ConnectorOAuthDiscovery, ConnectorOAuthDiscoveryParams, ConnectorRef, ConnectorStatus,
    ConnectorUpdateParams, ContentsQuery, Conversation, ConversationAgent, ConversationContains,
    ConversationCost, ConversationExperiment, ConversationExportInclude, ConversationExportParams,
    ConversationItemGetParams, ConversationItemInclude, ConversationItemListParams,
    ConversationListParams, ConversationMetrics, ConversationOwner, ConversationRecipe,
    ConversationResolution, ConversationRuntime, ConversationSentiment, ConversationStatus,
    ConversationUsage, Credential, CredentialCreateParams, CredentialUpdateParams,
    CustomerMemberCreate, DataPlaneToken, Dimension, DisplayIdPrefixes, Endpoint, EndpointBrowser,
    EndpointInference, EndpointKind, EndpointListParams, EndpointMcpCheck, EndpointMetadata,
    EnqueuedConversation, EntityUid, Event, EventListParams, Experiment, ExperimentGoal,
    ExperimentGoalComponent, ExperimentGoalDirection, ExperimentGoalGuard, ExperimentListParams,
    ExperimentStatus, FeatureFlagValue, FeedbackEvent, FeedbackPayload, File, FileCreateText,
    FileListParams, FileType, FileUpdate, FileVersionCreateText, FileVersionListParams,
    GithubInstallationRepository, HavingTerm, Image, ImageCreate, ImageKind, ImageListParams,
    ImageProvenance, ImageScanStatus, ImageSource, ImageSourceKind, ImageStatus, InferenceBackend,
    InferenceStatus, Integration, IntegrationAccessToken, IntegrationAccessTokenParams,
    IntegrationCreateParams, IntegrationRepositories, IntegrationStatus,
    IntegrationTokenPermission, IntegrationType, IntegrationUpdateParams, IntrospectionEventName,
    Issue, IssueActivityBasePayload, IssueActivityEvent, IssueActivityPayload, IssueAttachment,
    IssueAttachmentCreate, IssueComment, IssueCommentedPayload, IssueCreateParams,
    IssueCreatedPayload, IssueDeletedPayload, IssueEventReference, IssueFieldChange, IssueFile,
    IssueInclude, IssueLink, IssueListParams, IssueMember, IssueMemberRelation, IssueOwner,
    IssuePriority, IssueSpanReference, IssueStatus, IssueUpdateParams, IssueUpdatedPayload, Judge,
    JudgeGoalComponent, JudgeListParams, JudgeUpdateParams, JudgementBasePayload,
    JudgementEgressPayload, JudgementEvent, JudgementPayload, JudgementVerdictPayload, Lane,
    LaneRef, McpCheckStatus, Me, Member, MemberConnection, MemberConnectionCreate,
    MemberConnectionListParams, MemberCreateParams, MemberListParams, MemberType,
    MemberUpdateParams, MetricDimensionValue, MetricFilter, MetricRow, MetricSpec, MetricValue,
    MetricsConfig, MetricsMeta, MetricsQuery, MetricsResponse, MetricsWindow, ObservationEvent,
    ObservationPayload, ObservationSynthesisCompletedEvent, ObservationSynthesisCompletedPayload,
    ObservationSynthesisStatus, ObservationSynthesisTriggerResult, OrderTerm, Organization,
    Paginated, PaginationParams, PasskeyRequirement, PatternAssignmentEvent,
    PatternAssignmentPayload, PatternEvent, PatternPayload, PolicyEntity, Project,
    ProjectCreateParams, ProjectListParams, ProjectSelector, ProjectUpdateParams, Recipe,
    RecipeListParams, RecipeTrainingProvider, RecipeTrainingSpec, RecipeValidation,
    RecipeValidationDiagnostic, RecipeValidationSeverity, RecipeValidationSpan,
    RecipeValidationStatus, RemotesConnectDocs, Repository, RepositoryAccessGrant,
    RepositoryAccessParams, RepositoryBranch, RepositoryBranchSort, RepositoryCommit,
    RepositoryCommitDetail, RepositoryCommitFile, RepositoryCommitFileStatus,
    RepositoryCommitPerson, RepositoryContent, RepositoryDirectory, RepositoryEntry,
    RepositoryEntryType, RepositoryFile, RepositoryListParams, RepositoryMergeCommit,
    RepositoryMergeCreate, RepositoryProvider, RepositoryProvisioningStatus, ResourceShare,
    ResumeEntry, Routine, RoutineCondition, RoutineConditionType, RoutineCreateParams,
    RoutineExecutionStatus, RoutineGithubTrigger, RoutineKind, RoutineLinearTrigger,
    RoutineListParams, RoutineMetadata, RoutineParameters, RoutineScheduleTrigger,
    RoutineSkipReason, RoutineSkippedEvent, RoutineSkippedPayload, RoutineSlackTrigger,
    RoutineTrigger, RoutineTriggerEventRef, RoutineTriggerParams, RoutineTriggerRequest,
    RoutineTriggerResponse, RoutineTriggerType, RoutineTriggeredEvent, RoutineTriggeredPayload,
    RoutineUpdateParams, RoutineWebhookTrigger, RunCaller, RunCallerLibrary, RunCallerPage,
    RunRequest, RunnerContext, RunnerDeployment, RunnerIdentity, RunnerSpec, Runtime,
    RuntimeListParams, RuntimeLlmMode, RuntimeMcpRequirement, RuntimePeering,
    RuntimePeeringListParams, RuntimeSettingListParams, RuntimeUpdateParams, SeatTier, Secret,
    ShareCreate, ShareListParams, ShareResourceType, ShareUpdate, SignInSettings, SortDirection,
    SseEvent, StringOrUuid, Task, TaskCancelOptions, TaskCancelResponse, TaskCommand,
    TaskCommandKind, TaskCommandListParams, TaskCommandSpec, TaskCommandStatus, TaskCreate,
    TaskCreateResponse, TaskFileRef, TaskKind, TaskListParams, TaskPrompt, TaskRepoRequest,
    TaskRun, TaskRunCreate, TaskRunKind, TaskRunResponse, TaskRunResume, TaskStatus, TaskUpdate,
    TelemetryGoalComponent, TimeDimension, TokenCreateParams, Trajectory,
    TrajectoryAssistantRecord, TrajectoryMetaRecord, TrajectoryReasoningRecord, TrajectoryRecord,
    TrajectoryToolCall, TrajectoryToolRecord, TrajectoryUserRecord, TypedEvent, Variable,
    VariableCreateParams, VariableKind, VariableUpdateParams, WebhookSecret, WebhookSecretCreated,
    WebhookSecretStatus, WebhookSecretType, WsAuthenticationDocs, WsFrameDocs,
    WsMessageProtocolDocs, ROUTINE_PARAMETERS_FILE_NAME, WEBHOOK_CONNECTOR_PROVIDER,
};
// The project-authoring writes, behind the `authoring` feature.
#[cfg(feature = "authoring")]
pub use schemas::{
    EndpointCreateParams, EndpointInferenceReplicas, EndpointInferenceSpec,
    EndpointMcpCheckRequest, EndpointUpdateParams, GithubRepositoryCreateParams,
    HostedRepositoryCreateParams, RecipeCreateParams, RecipeRepositorySource, RecipeUpdateParams,
    RecipeValidationUpdate, RepositoryCreateParams, RuntimeCreateParams,
};
pub use shares::Shares;
pub use sse::{parse_sse_response, parse_sse_response_with_limit, DEFAULT_MAX_SSE_FRAME_BYTES};
pub use tasks::{RunHandle, TaskCommands, TaskRuns, Tasks, MAX_COMMAND_WAIT_SECONDS};
pub use telemetry::{
    ConversationExport, ConversationExportFormat, Conversations, Events, Metrics,
    NEXT_CURSOR_HEADER,
};
