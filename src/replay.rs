use std::collections::{BTreeMap, HashMap};

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::FromRow;
use uuid::Uuid;

use crate::{
    db::State,
    model::{ENGINE, Event, Selection, valid_name},
    search::Search,
    worker,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewReplay {
    pub baseline_release: Option<String>,
    pub candidate_release: String,
    pub selection: Selection,
}

#[derive(FromRow, Serialize)]
pub struct ReplayStatus {
    pub id: Uuid,
    pub baseline_release: String,
    pub candidate_release: String,
    pub selection: sqlx::types::Json<Selection>,
    pub created_at: DateTime<Utc>,
    pub published_name: Option<String>,
    pub jobs: i64,
    pub completed: i64,
    pub errors: i64,
}

const STATUS_SQL: &str = "SELECT replays.*, COUNT(jobs.id) AS jobs,
    COUNT(jobs.id) FILTER (WHERE jobs.search_done AND jobs.lake_key IS NOT NULL) AS completed,
    COUNT(jobs.id) FILTER (WHERE jobs.last_error IS NOT NULL) AS errors
    FROM replays LEFT JOIN jobs ON jobs.replay_id=replays.id";

pub fn dataset(id: Uuid, baseline: bool) -> String {
    format!(
        "replay-{}{}",
        id.simple(),
        if baseline { "-base" } else { "" }
    )
}

pub async fn resolve(state: &State, name: &str) -> Result<String> {
    if name == "live" {
        return Ok("live".into());
    }
    ensure!(valid_name(name), "invalid dataset name");
    let id: Uuid = sqlx::query_scalar("SELECT id FROM replays WHERE published_name=$1")
        .bind(name)
        .fetch_optional(&state.db)
        .await?
        .context("dataset not found")?;
    Ok(dataset(id, false))
}

pub async fn create(state: &State, request: NewReplay) -> Result<ReplayStatus> {
    let baseline = match request.baseline_release {
        Some(id) => id,
        None => state.active_release().await?,
    };
    let candidate = request.candidate_release;
    let scope = request.selection;
    ensure!(
        scope.sources.len() <= 100 && scope.sources.iter().all(|source| valid_name(source)),
        "invalid replay source selection"
    );
    if let (Some(from), Some(until)) = (scope.from, scope.until) {
        ensure!(from < until, "invalid replay time range");
    }
    for id in [&baseline, &candidate] {
        let release = state.release(id).await?;
        ensure!(
            release.engine == ENGINE,
            "requested release requires worker engine {}",
            release.engine
        );
    }
    let id = Uuid::new_v4();
    let max_segments: i64 = crate::setting("ULPF_MAX_REPLAY_SEGMENTS", "20000").parse()?;
    let mut transaction = state.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *transaction)
        .await?;
    let segments: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM segments WHERE verified AND ($1::timestamptz IS NULL OR last_received >= $1)
         AND ($2::timestamptz IS NULL OR first_received < $2) ORDER BY partition_id,start_offset LIMIT $3")
        .bind(scope.from).bind(scope.until).bind(max_segments + 1).fetch_all(&mut *transaction).await?;
    ensure!(
        !segments.is_empty(),
        "no archived segments match the replay time range"
    );
    ensure!(
        segments.len() as i64 <= max_segments,
        "replay exceeds segment quota; narrow the time range"
    );
    sqlx::query("INSERT INTO replays (id,baseline_release,candidate_release,selection) VALUES ($1,$2,$3,$4)")
        .bind(id).bind(&baseline).bind(&candidate).bind(sqlx::types::Json(scope))
        .execute(&mut *transaction).await?;
    for (name, release) in [
        (dataset(id, true), baseline),
        (dataset(id, false), candidate),
    ] {
        sqlx::query(
            "INSERT INTO jobs (segment_id,dataset,release_id,replay_id)
            SELECT unnest($1::text[]),$2,$3,$4",
        )
        .bind(&segments)
        .bind(name)
        .bind(release)
        .bind(id)
        .execute(&mut *transaction)
        .await?;
    }
    sqlx::query("INSERT INTO audit (actor,action,subject) VALUES ('operator','replay_create',$1)")
        .bind(id.to_string())
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    status(state, id).await
}

pub async fn status(state: &State, id: Uuid) -> Result<ReplayStatus> {
    let query = format!("{STATUS_SQL} WHERE replays.id=$1 GROUP BY replays.id");
    sqlx::query_as(&query)
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .context("replay not found")
}

pub async fn list(state: &State) -> Result<Vec<ReplayStatus>> {
    let query =
        format!("{STATUS_SQL} GROUP BY replays.id ORDER BY replays.created_at DESC LIMIT 100");
    Ok(sqlx::query_as(&query).fetch_all(&state.db).await?)
}

#[derive(FromRow)]
struct Pair {
    baseline: String,
    candidate: String,
}

pub async fn compare(state: &State, replay: &ReplayStatus) -> Result<Value> {
    ensure!(
        replay.completed == replay.jobs && replay.jobs > 0,
        "replay has unfinished delivery work"
    );
    let pairs: Vec<Pair> = sqlx::query_as(
        "SELECT a.projection_key AS baseline,b.projection_key AS candidate FROM jobs a
        JOIN jobs b ON a.segment_id=b.segment_id AND a.replay_id=b.replay_id
        WHERE a.replay_id=$1 AND a.dataset=$2 AND b.dataset=$3 ORDER BY a.segment_id",
    )
    .bind(replay.id)
    .bind(dataset(replay.id, true))
    .bind(dataset(replay.id, false))
    .fetch_all(&state.db)
    .await?;
    let mut seen = 0;
    let mut recovered = 0;
    let mut changed = 0;
    let mut before_counts = BTreeMap::<String, usize>::new();
    let mut after_counts = BTreeMap::<String, usize>::new();
    let mut before_coverage = BTreeMap::<String, usize>::new();
    let mut after_coverage = BTreeMap::<String, usize>::new();
    let mut examples = Vec::new();
    for pair in pairs {
        let (baseline, candidate) = tokio::try_join!(
            worker::read_projection(state, &pair.baseline),
            worker::read_projection(state, &pair.candidate)
        )?;
        ensure!(
            baseline.len() == candidate.len(),
            "replay selection changed between versions"
        );
        let previous: HashMap<_, _> = baseline
            .into_iter()
            .map(|event| (event.event_id.clone(), event))
            .collect();
        for next in candidate {
            let before = previous
                .get(&next.event_id)
                .context("baseline and candidate contain different capture IDs")?;
            ensure!(
                before.raw_ref.sha256 == next.raw_ref.sha256,
                "replay reported conflicting original hashes"
            );
            seen += 1;
            *before_counts.entry(before.status.clone()).or_default() += 1;
            *after_counts.entry(next.status.clone()).or_default() += 1;
            track_coverage(before, &mut before_coverage);
            track_coverage(&next, &mut after_coverage);
            if before.status == "quarantined" && next.status != "quarantined" {
                recovered += 1;
            }
            if before.ocsf != next.ocsf || before.status != next.status {
                changed += 1;
                if examples.len() < 30 {
                    examples.push(json!({ "event_id":next.event_id, "source":next.source_id, "sha256":next.raw_ref.sha256,
                        "before":{"status":before.status,"diagnostics":before.diagnostics,"ocsf":before.ocsf},
                        "after":{"status":next.status,"diagnostics":next.diagnostics,"ocsf":next.ocsf} }));
                }
            }
        }
    }
    Ok(
        json!({"events":seen,"recovered":recovered,"changed":changed,"before":before_counts,"after":after_counts,
        "coverage_before":before_coverage,"coverage_after":after_coverage,"examples":examples}),
    )
}

fn track_coverage(event: &Event, counts: &mut BTreeMap<String, usize>) {
    for field in &event.lineage {
        if field.state == "mapped" {
            *counts.entry(field.target.clone()).or_default() += 1;
        }
    }
}

pub async fn publish(
    state: &State,
    search: &Search,
    id: Uuid,
    name: &str,
    actor: &str,
) -> Result<()> {
    ensure!(
        valid_name(name) && name != "live" && !name.starts_with("replay-"),
        "invalid dataset name"
    );
    let run = status(state, id).await?;
    ensure!(
        run.completed == run.jobs && run.jobs > 0,
        "replay is still running"
    );
    search.refresh(&dataset(id, false)).await?;
    let mut transaction = state.db.begin().await?;
    let result = sqlx::query("UPDATE replays SET published_name=$2 WHERE id=$1 AND (published_name IS NULL OR published_name=$2)")
        .bind(id).bind(name).execute(&mut *transaction).await?;
    ensure!(
        result.rows_affected() == 1,
        "dataset already published with another name"
    );
    sqlx::query("INSERT INTO audit (actor,action,subject) VALUES ($1,'replay_publish',$2)")
        .bind(actor)
        .bind(name)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(())
}
