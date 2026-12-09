use std::{
    path::PathBuf,
    sync::{Arc, atomic::Ordering},
};

use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Path, Query, State as Extract},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use futures_util::{StreamExt, stream};
use serde::Deserialize;
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;

use crate::{
    archive,
    db::State,
    evidence,
    ingest::{self, Admission},
    model::{ENGINE, EventId, Frame, Source, sha256, valid_name},
    parser::{self, Parser},
    replay::{self, NewReplay},
    search::{EventQuery, Search},
    worker,
};

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Admin,
    Viewer,
    Investigator,
    Operator,
    Ingest,
}

impl Role {
    fn name(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Viewer => "viewer",
            Self::Investigator => "investigator",
            Self::Operator => "operator",
            Self::Ingest => "ingest",
        }
    }
}

struct Auth(Vec<(String, Role)>);
impl Auth {
    fn configured() -> Result<Self> {
        let mut tokens = Vec::new();
        for (name, role, required) in [
            ("ULPF_ADMIN_TOKEN", Role::Admin, true),
            ("ULPF_VIEWER_TOKEN", Role::Viewer, false),
            ("ULPF_INVESTIGATOR_TOKEN", Role::Investigator, false),
            ("ULPF_OPERATOR_TOKEN", Role::Operator, false),
            ("ULPF_INGEST_TOKEN", Role::Ingest, true),
        ] {
            match std::env::var(name) {
                Ok(value) => {
                    ensure!(
                        value.len() >= 24 && value.is_ascii(),
                        "{name} must contain at least 24 ASCII characters"
                    );
                    let hash = sha256(value.as_bytes());
                    ensure!(
                        !tokens.iter().any(|(existing, _)| *existing == hash),
                        "roles must have different credentials"
                    );
                    tokens.push((hash, role));
                }
                Err(_) if required => anyhow::bail!("{name} is required"),
                _ => {}
            }
        }
        Ok(Self(tokens))
    }

    fn require(&self, headers: &HeaderMap, roles: &[Role]) -> ApiResult<Role> {
        let value = headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .filter(|value| value.len() <= 512)
            .ok_or_else(|| fault(StatusCode::UNAUTHORIZED, "A workspace token is required"))?;
        let hash = sha256(value.as_bytes());
        let role = self
            .0
            .iter()
            .find(|(candidate, _)| bool::from(candidate.as_bytes().ct_eq(hash.as_bytes())))
            .map(|(_, role)| *role)
            .ok_or_else(|| fault(StatusCode::UNAUTHORIZED, "Invalid workspace token"))?;
        if role == Role::Admin || roles.contains(&role) {
            Ok(role)
        } else {
            Err(fault(
                StatusCode::FORBIDDEN,
                "This role cannot perform the requested operation",
            ))
        }
    }
}

#[derive(Clone)]
struct Api {
    state: State,
    search: Search,
    admission: Admission,
    auth: Arc<Auth>,
}

#[derive(Debug)]
enum ApiError {
    Public(StatusCode, String),
    Internal(anyhow::Error),
}
type ApiResult<T> = std::result::Result<T, ApiError>;
const VIEW: &[Role] = &[Role::Viewer, Role::Investigator, Role::Operator];
const OPERATE: &[Role] = &[Role::Operator];
const RAW: &[Role] = &[Role::Investigator];

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, description) = match self {
            Self::Public(status, description) => (status, description),
            Self::Internal(error) => {
                tracing::warn!(reason=%error, "request failed");
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    "An internal service is temporarily unavailable".into(),
                )
            }
        };
        (status, Json(json!({"error":description}))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(value: anyhow::Error) -> Self {
        Self::Internal(value)
    }
}
impl From<sqlx::Error> for ApiError {
    fn from(value: sqlx::Error) -> Self {
        Self::Internal(value.into())
    }
}

fn fault(status: StatusCode, message: impl Into<String>) -> ApiError {
    ApiError::Public(status, message.into())
}
fn invalid(error: impl std::fmt::Display) -> ApiError {
    fault(StatusCode::BAD_REQUEST, error.to_string())
}
fn missing(error: impl std::fmt::Display) -> ApiError {
    fault(StatusCode::NOT_FOUND, error.to_string())
}

pub async fn serve(state: State) -> Result<()> {
    let api = Api {
        admission: Admission::new(state.clone())?,
        search: Search::new(&state),
        state,
        auth: Arc::new(Auth::configured()?),
    };
    let max = api.admission.max;
    let app = Router::new()
        .route("/healthz", get(health))
        .route("/metrics", get(metrics))
        .route(
            "/api/v1/openapi.yaml",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/yaml")],
                    include_str!("../contracts/openapi.yaml"),
                )
            }),
        )
        .route("/api/v1/session", get(session))
        .route("/api/v1/overview", get(overview))
        .route("/api/v1/sources", get(sources).post(save_source))
        .route(
            "/api/v1/ingest/{source}",
            post(ingest_one).layer(DefaultBodyLimit::max(max)),
        )
        .route("/api/v1/imports/{source}", post(import_file))
        .route("/api/v1/imports/{id}/original", get(original_file))
        .route("/api/v1/events", get(events))
        .route("/api/v1/events/{id}", get(event))
        .route("/api/v1/events/{id}/raw", get(raw))
        .route("/api/v1/events/{id}/evidence", get(signed_evidence))
        .route("/api/v1/events/{id}/decoded", get(decoded))
        .route("/api/v1/packs", get(packs).post(install_pack))
        .route("/api/v1/packs/sample", post(sample))
        .route("/api/v1/packs/validate", post(validate_pack))
        .route("/api/v1/releases/{id}/activate", post(activate))
        .route("/api/v1/replays", get(replays).post(create_replay))
        .route("/api/v1/replays/{id}", get(replay_status))
        .route("/api/v1/replays/{id}/publish", post(publish_replay))
        .route("/api/v1/datasets/{dataset}/manifest", get(manifest))
        .route("/api/v1/datasets/{dataset}/ocsf", get(export_ocsf))
        .route("/api/v1/datasets/{dataset}/files/{file}", get(parquet_file))
        .nest(
            "/api/v1",
            Router::new().fallback(|| async { fault(StatusCode::NOT_FOUND, "Unknown API route") }),
        )
        .with_state(api);
    let root = PathBuf::from(crate::setting("ULPF_WEB_DIR", "web/dist"));
    let router = app.fallback_service(
        ServeDir::new(&root).not_found_service(ServeFile::new(root.join("index.html"))),
    );
    let bind = crate::setting("ULPF_HTTP_ADDR", "127.0.0.1:8080");
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    tracing::info!(%bind, "operator API listening");
    axum::serve(listener, router).await?;
    Ok(())
}

async fn session(Extract(api): Extract<Api>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let role = api.auth.require(&headers, VIEW)?;
    Ok(Json(json!({"role":role.name()})))
}
async fn health(Extract(api): Extract<Api>) -> ApiResult<Json<Value>> {
    sqlx::query("SELECT 1").execute(&api.state.db).await?;
    Ok(Json(
        json!({"api":"ready","accepting":api.admission.accepting(),"engine":ENGINE}),
    ))
}

async fn overview(Extract(api): Extract<Api>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    api.auth.require(&headers, VIEW)?;
    let (archive_lag, archive_healthy) = archive::lag(&api.state.db).await?;
    let (archived, pending, errors): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COALESCE(SUM(record_count),0)::bigint FROM segments WHERE verified),
        (SELECT COUNT(*) FROM jobs WHERE NOT search_done OR lake_key IS NULL),
        (SELECT COUNT(*) FROM jobs WHERE last_error IS NOT NULL)",
    )
    .fetch_one(&api.state.db)
    .await?;
    let search = api.search.overview("live").await;
    let search_online = search.is_ok();
    let search = search.unwrap_or_else(|_| json!({"total":null,"aggregations":null}));
    let registered = api.state.sources().await?;
    let buckets = search["aggregations"]["sources"]["buckets"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let sources: Vec<_> = registered.iter().map(|source| {
        let row = buckets.iter().find(|row| row["key"] == source.id).cloned().unwrap_or(Value::Null);
        let val = |key: &Value| key.as_u64().unwrap_or(0);
        let recent = val(&row["recent"]["doc_count"]);
        let prior = val(&row["prior"]["doc_count"]);
        let issue_rate = |window: &Value, field| val(&window[field]["doc_count"]) as f64 / val(&window["doc_count"]).max(1) as f64;
        let drift = recent >= 10 && (["bad", "missing"].into_iter().any(|field| {
            let current = issue_rate(&row["recent"], field);
            current >= 0.2 && (prior < 10 || current - issue_rate(&row["prior"], field) >= 0.1)
        }));
        json!({"id":source.id,"label":source.label,"vendor":source.vendor,"pack":source.pack,
            "events":val(&row["doc_count"]),"quarantined":val(&row["bad"]["doc_count"]),"drift":drift})
    }).collect();
    Ok(Json(
        json!({"stream_id":api.state.stream,"engine":ENGINE,"active_release":api.state.active_release().await?,
        "accepting":api.admission.accepting(),"archive_healthy":archive_healthy,"archive_lag":archive_lag,
        "archived":archived,"pending_jobs":pending,"failing_jobs":errors,"search_online":search_online,
        "search":search,"sources":sources}),
    ))
}

async fn metrics(Extract(api): Extract<Api>, headers: HeaderMap) -> ApiResult<String> {
    api.auth.require(&headers, VIEW)?;
    let (lag, healthy) = archive::lag(&api.state.db).await?;
    let (pending, errors): (i64, i64) = sqlx::query_as(
        "SELECT
        COUNT(*) FILTER (WHERE NOT search_done OR lake_key IS NULL),
        COUNT(*) FILTER (WHERE last_error IS NOT NULL) FROM jobs",
    )
    .fetch_one(&api.state.db)
    .await?;
    Ok(format!(
        "ulpf_archive_lag {lag}\nulpf_archive_healthy {}\nulpf_pending_jobs {pending}\nulpf_failing_jobs {errors}\nulpf_http_admitted_total {}\n",
        i32::from(healthy),
        api.admission.counters.admitted.load(Ordering::Relaxed)
    ))
}

async fn sources(Extract(api): Extract<Api>, headers: HeaderMap) -> ApiResult<Json<Vec<Source>>> {
    let role = api.auth.require(&headers, VIEW)?;
    let mut rows = api.state.sources().await?;
    if role != Role::Admin {
        for source in &mut rows {
            source.peer_ip = None;
            source.certificate_sha256 = None;
        }
    }
    Ok(Json(rows))
}
async fn save_source(
    Extract(api): Extract<Api>,
    headers: HeaderMap,
    Json(mut source): Json<Source>,
) -> ApiResult<(StatusCode, Json<Source>)> {
    let role = api.auth.require(&headers, &[])?;
    if let Some(certificate) = &mut source.certificate_sha256 {
        certificate.make_ascii_lowercase();
    }
    source.validate().map_err(invalid)?;
    if let Some(pack) = &source.pack {
        let release = api
            .state
            .release(&api.state.active_release().await?)
            .await?;
        if !release.packs.0.0.contains_key(pack) {
            return Err(invalid("source pack is absent from the active release"));
        }
    }
    api.state.put_source(&source).await?;
    api.state
        .audit(role.name(), "source_upsert", &source.id)
        .await?;
    Ok((StatusCode::CREATED, Json(source)))
}

async fn source_for(api: &Api, id: &str) -> ApiResult<Source> {
    if !valid_name(id) {
        return Err(invalid("invalid source identifier"));
    }
    api.state
        .source(id)
        .await?
        .ok_or_else(|| missing("unknown source"))
}

async fn ingest_one(
    Extract(api): Extract<Api>,
    Path(source): Path<String>,
    headers: HeaderMap,
    data: Bytes,
) -> ApiResult<(StatusCode, Json<Value>)> {
    api.auth.require(&headers, &[Role::Ingest])?;
    let source = source_for(&api, &source).await?;
    let mut frame = Frame::new(source, "http", "body", data.to_vec());
    frame.claim = headers
        .get("x-device-name")
        .and_then(|value| value.to_str().ok())
        .filter(|value| value.len() <= 128)
        .map(str::to_owned);
    let digest = frame.sha256.clone();
    let received = frame.received;
    let id = api.admission.send(frame).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(
            json!({"event_id":id.to_string(),"status":"admitted","sha256":digest,"received":received}),
        ),
    ))
}

#[derive(Deserialize)]
struct ImportFraming {
    framing: Option<String>,
}

async fn import_file(
    Extract(api): Extract<Api>,
    Path(source): Path<String>,
    Query(query): Query<ImportFraming>,
    headers: HeaderMap,
    data: Body,
) -> ApiResult<(StatusCode, Json<ingest::ImportReceipt>)> {
    api.auth
        .require(&headers, &[Role::Ingest, Role::Operator])?;
    let source = source_for(&api, &source).await?;
    let framing = query.framing.as_deref().unwrap_or("line");
    if !matches!(framing, "line" | "csv" | "whole") {
        return Err(invalid("expected line, csv, or whole file framing"));
    }
    let result = ingest::import(&api.admission, source, framing, data).await?;
    Ok((StatusCode::ACCEPTED, Json(result)))
}

async fn original_file(
    Extract(api): Extract<Api>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let role = api.auth.require(&headers, RAW)?;
    let (sha, chunks) = ingest::import_chunks(&api.state, id)
        .await
        .map_err(missing)?;
    api.state
        .audit(role.name(), "file_download", &id.to_string())
        .await?;
    let blobs = api.state.blobs.clone();
    let content = stream::iter(chunks).then(move |chunk| {
        let blobs = blobs.clone();
        async move {
            let data = blobs.get(&chunk.key).await?;
            ensure!(
                data.len() == chunk.bytes && sha256(&data) == chunk.sha256,
                "file chunk integrity mismatch"
            );
            Ok::<Bytes, anyhow::Error>(data)
        }
    });
    Ok(download(
        Body::from_stream(content),
        "application/octet-stream",
        "original-log.bin",
        Some(&sha),
    ))
}

async fn events(
    Extract(api): Extract<Api>,
    headers: HeaderMap,
    Query(request): Query<EventQuery>,
) -> ApiResult<Json<Value>> {
    api.auth.require(&headers, VIEW)?;
    let dataset = replay::resolve(&api.state, request.dataset.as_deref().unwrap_or("live"))
        .await
        .map_err(missing)?;
    Ok(Json(api.search.events(&dataset, request).await?))
}

#[derive(Default, Deserialize)]
struct Dataset {
    dataset: Option<String>,
}

async fn event(
    Extract(api): Extract<Api>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<Dataset>,
) -> ApiResult<Json<Value>> {
    api.auth.require(&headers, VIEW)?;
    let _: EventId = id.parse().map_err(invalid)?;
    let dataset = replay::resolve(&api.state, query.dataset.as_deref().unwrap_or("live"))
        .await
        .map_err(missing)?;
    Ok(Json(
        api.search
            .event(&dataset, &id)
            .await?
            .ok_or_else(|| missing("event not found in dataset"))?,
    ))
}

fn download(body: Body, kind: &str, file: &str, digest: Option<&str>) -> Response {
    let mut response = Response::new(body);
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(kind).expect("valid media type"),
    );
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{file}\"")).expect("safe filename"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    if let Some(digest) = digest {
        response.headers_mut().insert(
            "x-raw-sha256",
            HeaderValue::from_str(digest).expect("valid digest"),
        );
    }
    response
}

async fn raw(
    Extract(api): Extract<Api>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let role = api.auth.require(&headers, RAW)?;
    let position: EventId = id.parse().map_err(invalid)?;
    let (_, frame) = archive::frame_for(&api.state, position)
        .await
        .map_err(missing)?;
    api.state.audit(role.name(), "raw_download", &id).await?;
    Ok(download(
        Body::from(frame.payload),
        "application/octet-stream",
        "raw-event.bin",
        Some(&frame.sha256),
    ))
}

async fn signed_evidence(
    Extract(api): Extract<Api>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let role = api.auth.require(&headers, RAW)?;
    let (segment, frame) = archive::frame_for(&api.state, id.parse().map_err(invalid)?)
        .await
        .map_err(missing)?;
    let key =
        std::env::var("ULPF_SIGNING_KEY_HEX").context("evidence signing key is unavailable")?;
    let evidence = evidence::make(id.clone(), segment.id, &frame, &key)?;
    api.state.audit(role.name(), "evidence_export", &id).await?;
    Ok(download(
        Body::from(serde_json::to_vec_pretty(&evidence).context("encode evidence")?),
        "application/json",
        "ulpf-evidence.json",
        None,
    ))
}

async fn decoded(
    Extract(api): Extract<Api>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<Dataset>,
) -> ApiResult<Response> {
    let role = api.auth.require(&headers, RAW)?;
    let position: EventId = id.parse().map_err(invalid)?;
    let dataset = replay::resolve(&api.state, query.dataset.as_deref().unwrap_or("live"))
        .await
        .map_err(missing)?;
    let projected = api
        .search
        .event(&dataset, &id)
        .await?
        .context("event projection not found")?;
    let release_id = projected["release_id"]
        .as_str()
        .context("missing original projection release")?;
    let (segment, frame) = archive::frame_for(&api.state, position).await?;
    let release = api.state.release(release_id).await?;
    if release.engine != ENGINE {
        return Err(fault(
            StatusCode::CONFLICT,
            "Archived decoder engine is required",
        ));
    }
    let parser = Parser::compile(&release.packs.0)?;
    let parsed = parser.parse(position, &frame, &segment.id, release_id);
    api.state.audit(role.name(), "decoded_access", &id).await?;
    let mut response = Json(
        json!({"extracted":parsed.extracted,"file":frame.file,"transport":frame.transport,
        "peer":frame.peer,"framing":frame.framing,"declared_device":frame.claim}),
    )
    .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

async fn packs(Extract(api): Extract<Api>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    api.auth.require(&headers, OPERATE)?;
    let release = api
        .state
        .release(&api.state.active_release().await?)
        .await?;
    let history: Vec<(String, String)> =
        sqlx::query_as("SELECT id,engine FROM releases ORDER BY created_at DESC LIMIT 100")
            .fetch_all(&api.state.db)
            .await?;
    let versions: Vec<_> = history
        .iter()
        .map(|(id, engine)| json!({"id":id,"engine":engine}))
        .collect();
    Ok(Json(
        json!({"active_release":release.id,"packs":release.packs.0,"releases":versions}),
    ))
}

#[derive(Deserialize)]
struct Workbench {
    yaml: Option<String>,
    sample: Option<String>,
    expect_status: Option<String>,
    expect_source_ip: Option<String>,
}

async fn sample(
    Extract(api): Extract<Api>,
    headers: HeaderMap,
    Json(request): Json<Workbench>,
) -> ApiResult<Json<Value>> {
    api.auth.require(&headers, OPERATE)?;
    let pack = request
        .yaml
        .as_deref()
        .filter(|yaml| !yaml.is_empty())
        .map(parser::pack_from_yaml)
        .transpose()
        .map_err(invalid)?;
    let sample = request
        .sample
        .as_deref()
        .ok_or_else(|| invalid("sample is required"))?;
    Ok(Json(parser::sample_fields(pack, sample).map_err(invalid)?))
}

fn preview(request: &Workbench) -> Result<(parser::Pack, Option<Value>)> {
    let pack = parser::pack_from_yaml(request.yaml.as_deref().context("pack YAML is required")?)?;
    let evaluated = request
        .sample
        .as_ref()
        .map(|sample| {
            ensure!(sample.len() <= 256 * 1024, "sample exceeds 256 KiB");
            let frame = Frame::new(
                Source {
                    id: "fixture".into(),
                    pack: Some(pack.id.clone()),
                    vendor: pack.vendor.clone(),
                    ..Source::default()
                },
                "sample",
                "whole",
                sample.as_bytes().to_vec(),
            );
            let id = EventId {
                stream: Uuid::nil(),
                partition: 0,
                offset: 0,
            };
            let parser =
                Parser::compile(&parser::Bundle([(pack.id.clone(), pack.clone())].into()))?;
            let event = parser.parse(id, &frame, "fixture", "candidate").event;
            if let Some(status) = &request.expect_status {
                ensure!(
                    event.status == *status,
                    "fixture expected {status}, got {}",
                    event.status
                );
            }
            if let Some(ip) = &request.expect_source_ip {
                ensure!(
                    event.source_ip.as_ref() == Some(ip),
                    "fixture source IP assertion failed"
                );
            }
            Ok::<Value, anyhow::Error>(serde_json::to_value(event)?)
        })
        .transpose()?;
    Ok((pack, evaluated))
}

async fn validate_pack(
    Extract(api): Extract<Api>,
    headers: HeaderMap,
    Json(request): Json<Workbench>,
) -> ApiResult<Json<Value>> {
    api.auth.require(&headers, OPERATE)?;
    let (pack, preview) = preview(&request).map_err(invalid)?;
    Ok(Json(
        json!({"valid":true,"id":pack.id,"version":pack.version,"preview":preview}),
    ))
}

async fn install_pack(
    Extract(api): Extract<Api>,
    headers: HeaderMap,
    Json(request): Json<Workbench>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let role = api.auth.require(&headers, OPERATE)?;
    let (pack, result) = preview(&request).map_err(invalid)?;
    let mut bundle = api
        .state
        .release(&api.state.active_release().await?)
        .await?
        .packs
        .0;
    bundle.0.insert(pack.id.clone(), pack);
    let release = api.state.store_release(&bundle).await?;
    api.state
        .audit(role.name(), "release_install", &release)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({"release_id":release,"preview":result})),
    ))
}

async fn activate(
    Extract(api): Extract<Api>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let role = api.auth.require(&headers, OPERATE)?;
    let release = api.state.release(&id).await.map_err(missing)?;
    if release.engine != ENGINE {
        return Err(fault(
            StatusCode::CONFLICT,
            "Install the matching engine first",
        ));
    }
    let mut transaction = api.state.db.begin().await?;
    sqlx::query("UPDATE pipeline SET active_release=$1")
        .bind(&id)
        .execute(&mut *transaction)
        .await?;
    sqlx::query("INSERT INTO audit (actor,action,subject) VALUES ($1,'release_activate',$2)")
        .bind(role.name())
        .bind(&id)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn create_replay(
    Extract(api): Extract<Api>,
    headers: HeaderMap,
    Json(request): Json<NewReplay>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    api.auth.require(&headers, OPERATE)?;
    let replay = replay::create(&api.state, request).await.map_err(invalid)?;
    Ok((StatusCode::ACCEPTED, Json(json!(replay))))
}
async fn replays(Extract(api): Extract<Api>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    api.auth.require(&headers, VIEW)?;
    Ok(Json(json!(replay::list(&api.state).await?)))
}
async fn replay_status(
    Extract(api): Extract<Api>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    api.auth.require(&headers, OPERATE)?;
    let status = replay::status(&api.state, id).await.map_err(missing)?;
    let diff = if status.completed == status.jobs && status.jobs > 0 {
        Some(replay::compare(&api.state, &status).await?)
    } else {
        None
    };
    Ok(Json(json!({"run":status,"comparison":diff})))
}

#[derive(Deserialize)]
struct Publish {
    name: String,
}

async fn publish_replay(
    Extract(api): Extract<Api>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(request): Json<Publish>,
) -> ApiResult<StatusCode> {
    let role = api.auth.require(&headers, OPERATE)?;
    replay::publish(&api.state, &api.search, id, &request.name, role.name())
        .await
        .map_err(invalid)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn manifest(
    Extract(api): Extract<Api>,
    headers: HeaderMap,
    Path(dataset): Path<String>,
) -> ApiResult<Json<Value>> {
    api.auth.require(&headers, VIEW)?;
    let name = replay::resolve(&api.state, &dataset)
        .await
        .map_err(missing)?;
    let rows: Vec<(String, String, i32, String)> = sqlx::query_as(
        "SELECT segment_id,lake_key,event_count,release_id FROM jobs
        WHERE dataset=$1 AND lake_key IS NOT NULL AND NOT EXISTS
        (SELECT 1 FROM compact_members WHERE compact_members.job_id=jobs.id) ORDER BY id",
    )
    .bind(&name)
    .fetch_all(&api.state.db)
    .await?;
    let compacted: Vec<(String, String, i32)> = sqlx::query_as(
        "SELECT id,lake_key,event_count FROM compactions WHERE dataset=$1 ORDER BY created_at",
    )
    .bind(&name)
    .fetch_all(&api.state.db)
    .await?;
    let mut files: Vec<_> = rows
        .into_iter()
        .map(|(id, key, count, release)| {
            json!({
                "segment_id":id,"storage_key":key,"rows":count,"release_id":release,
                "href":format!("/api/v1/datasets/{dataset}/files/{id}.parquet")
            })
        })
        .collect();
    files.extend(compacted.into_iter().map(|(id, key, count)| {
        json!({"storage_key":key,"rows":count,
        "href":format!("/api/v1/datasets/{dataset}/files/{id}.parquet")})
    }));
    Ok(Json(
        json!({"dataset":dataset,"schema_version":1,"files":files}),
    ))
}

async fn parquet_file(
    Extract(api): Extract<Api>,
    headers: HeaderMap,
    Path((dataset, file)): Path<(String, String)>,
) -> ApiResult<Response> {
    api.auth.require(&headers, VIEW)?;
    let name = replay::resolve(&api.state, &dataset)
        .await
        .map_err(missing)?;
    let id = file
        .strip_suffix(".parquet")
        .filter(|id| valid_name(id))
        .ok_or_else(|| invalid("invalid Parquet file ID"))?;
    let key: String = sqlx::query_scalar(
        "SELECT lake_key FROM jobs WHERE dataset=$1 AND segment_id=$2 AND lake_key IS NOT NULL
         UNION ALL SELECT lake_key FROM compactions WHERE dataset=$1 AND id=$2",
    )
    .bind(&name)
    .bind(id)
    .fetch_optional(&api.state.db)
    .await?
    .ok_or_else(|| missing("Parquet file is not committed"))?;
    let data = api.state.blobs.get(&key).await?;
    Ok(download(
        Body::from(data),
        "application/vnd.apache.parquet",
        &file,
        None,
    ))
}

async fn export_ocsf(
    Extract(api): Extract<Api>,
    headers: HeaderMap,
    Path(dataset): Path<String>,
) -> ApiResult<Response> {
    api.auth.require(&headers, VIEW)?;
    let name = replay::resolve(&api.state, &dataset)
        .await
        .map_err(missing)?;
    let files: Vec<String> = sqlx::query_scalar("SELECT projection_key FROM jobs WHERE dataset=$1 AND projection_key IS NOT NULL ORDER BY id")
        .bind(&name).fetch_all(&api.state.db).await?;
    let state = api.state.clone();
    let records = stream::iter(files).then(move |key| {
        let state = state.clone();
        async move {
            let mut output = Vec::new();
            for event in worker::read_projection(&state, &key).await? {
                if let Some(ocsf) = &event.ocsf {
                    serde_json::to_writer(&mut output, ocsf)?;
                    output.push(b'\n');
                }
            }
            Ok::<_, anyhow::Error>(Bytes::from(output))
        }
    });
    Ok(download(
        Body::from_stream(records),
        "application/x-ndjson",
        "ulpf-ocsf.ndjson",
        None,
    ))
}
