use std::{collections::HashMap, sync::Arc, time::Duration};

use anyhow::{Context, Result, ensure};
use arrow_array::{ArrayRef, Int64Array, RecordBatch, StringArray, UInt32Array, UInt64Array};
use arrow_schema::{DataType, Field, Schema};
use bytes::Bytes;
use parquet::{arrow::ArrowWriter, basic::Compression, file::properties::WriterProperties};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    archive,
    db::{Job, Segment, State},
    model::{ENGINE, Event, EventId, Selection},
    parser::Parser,
    search::Search,
};

pub async fn run(state: State) -> Result<()> {
    let search = Search::new(&state);
    let mut parsers: HashMap<String, Arc<Parser>> = HashMap::new();
    let mut iteration = 0_u64;
    tracing::info!("normalization worker running");
    loop {
        let prefer_replay = iteration.is_multiple_of(5);
        iteration = iteration.wrapping_add(1);
        let Some(job) = claim(&state.db, prefer_replay).await? else {
            tokio::time::sleep(Duration::from_millis(220)).await;
            continue;
        };
        if let Err(error) = process(&state, &search, &mut parsers, &job).await {
            tracing::warn!(job = job.id, reason = %error, "projection retry scheduled");
            sqlx::query("UPDATE jobs SET lease_until=NULL, lease_token=NULL,
                retry_at=now() + make_interval(secs=>LEAST(60, 1 << LEAST(attempts,6))), last_error=$3
                WHERE id=$1 AND lease_token=$2")
                .bind(job.id).bind(job.lease_token).bind(error.to_string().chars().take(512).collect::<String>())
                .execute(&state.db).await?;
        }
    }
}

async fn claim(db: &PgPool, prefer_replay: bool) -> Result<Option<Job>> {
    let mut transaction = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(26156)")
        .execute(&mut *transaction)
        .await?;
    let job = sqlx::query_as(
        "WITH candidate AS (
             SELECT id FROM jobs WHERE (NOT search_done OR lake_key IS NULL) AND retry_at <= now()
             AND (lease_until IS NULL OR lease_until < now())
             AND (replay_id IS NULL OR (SELECT COUNT(*) FROM jobs WHERE replay_id IS NOT NULL AND lease_until >= now()) < 2)
             ORDER BY CASE WHEN $1 THEN replay_id IS NULL ELSE replay_id IS NOT NULL END, id
             LIMIT 1 FOR UPDATE SKIP LOCKED
         )
         UPDATE jobs SET lease_token=$2, lease_until=now()+interval '3 minutes', attempts=attempts+1
         FROM candidate WHERE jobs.id=candidate.id
         RETURNING jobs.id,segment_id,dataset,release_id,replay_id,lease_token,attempts,lake_key,search_done")
        .bind(prefer_replay).bind(Uuid::new_v4()).fetch_optional(&mut *transaction).await?;
    transaction.commit().await?;
    Ok(job)
}

async fn process(
    state: &State,
    search: &Search,
    parsers: &mut HashMap<String, Arc<Parser>>,
    job: &Job,
) -> Result<()> {
    let segment: Segment = sqlx::query_as("SELECT * FROM segments WHERE id=$1 AND verified")
        .bind(&job.segment_id)
        .fetch_one(&state.db)
        .await?;
    if !parsers.contains_key(&job.release_id) {
        let release = state.release(&job.release_id).await?;
        ensure!(
            release.engine == ENGINE,
            "projection requires worker engine {}",
            release.engine
        );
        if parsers.len() >= 32 {
            parsers.clear();
        }
        parsers.insert(release.id, Arc::new(Parser::compile(&release.packs.0)?));
    }
    let parser = parsers[&job.release_id].clone();
    let selection = if let Some(replay) = job.replay_id {
        let row: sqlx::types::Json<Selection> =
            sqlx::query_scalar("SELECT selection FROM replays WHERE id=$1")
                .bind(replay)
                .fetch_one(&state.db)
                .await?;
        row.0
    } else {
        Selection::default()
    };
    let records = archive::read_segment(state, &segment).await?;
    let stream = state.stream;
    let release_id = job.release_id.clone();
    let segment_id = segment.id;
    let events = tokio::task::spawn_blocking(move || {
        records
            .into_iter()
            .filter(|capture| selection.includes(&capture.frame))
            .map(|capture| {
                parser
                    .parse(
                        EventId {
                            stream,
                            partition: segment.partition_id,
                            offset: capture.offset,
                        },
                        &capture.frame,
                        &segment_id,
                        &release_id,
                    )
                    .event
            })
            .collect::<Vec<_>>()
    })
    .await?;

    let prefix = format!("projections/v1/{}/{}", job.dataset, job.segment_id);
    let projection = format!("{prefix}.ndjson.zst");
    let lake = format!("{prefix}.parquet");

    if job.lake_key.is_none() {
        let (json, parquet) = projection_files(&events)?;
        state.blobs.put(&projection, json).await?;
        state.blobs.put(&lake, parquet).await?;
        sqlx::query("UPDATE jobs SET lake_key=$3, projection_key=$4, event_count=$5 WHERE id=$1 AND lease_token=$2")
            .bind(job.id).bind(job.lease_token).bind(&lake).bind(&projection).bind(events.len() as i32)
            .execute(&state.db).await?;
    }
    if !job.search_done {
        search.index(&job.dataset, &events).await?;
        sqlx::query("UPDATE jobs SET search_done=true WHERE id=$1 AND lease_token=$2")
            .bind(job.id)
            .bind(job.lease_token)
            .execute(&state.db)
            .await?;
    }
    sqlx::query("UPDATE jobs SET lease_until=NULL,lease_token=NULL,last_error=NULL WHERE id=$1 AND lease_token=$2")
        .bind(job.id).bind(job.lease_token).execute(&state.db).await?;
    tracing::debug!(
        job = job.id,
        attempt = job.attempts,
        events = events.len(),
        "projection delivered"
    );
    Ok(())
}

fn projection_files(events: &[Event]) -> Result<(Bytes, Bytes)> {
    let mut ndjson = Vec::new();
    for event in events {
        serde_json::to_writer(&mut ndjson, event)?;
        ndjson.push(b'\n');
    }
    Ok((zstd::bulk::compress(&ndjson, 3)?.into(), parquet(events)?))
}

pub fn parquet(events: &[Event]) -> Result<Bytes> {
    let schema = Arc::new(Schema::new(vec![
        Field::new("event_id", DataType::Utf8, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("vendor", DataType::Utf8, false),
        Field::new("received_ms", DataType::Int64, false),
        Field::new("event_time_ms", DataType::Int64, true),
        Field::new("time_basis", DataType::Utf8, false),
        Field::new("status", DataType::Utf8, false),
        Field::new("class_uid", DataType::UInt32, true),
        Field::new("severity_id", DataType::UInt32, true),
        Field::new("disposition", DataType::Utf8, true),
        Field::new("source_ip", DataType::Utf8, true),
        Field::new("destination_ip", DataType::Utf8, true),
        Field::new("bytes_total", DataType::UInt64, true),
        Field::new("release_id", DataType::Utf8, false),
        Field::new("raw_segment_id", DataType::Utf8, false),
        Field::new("raw_sha256", DataType::Utf8, false),
        Field::new("raw_bytes", DataType::UInt64, false),
        Field::new("ocsf_json", DataType::Utf8, true),
    ]));
    let ocsf: Vec<Option<String>> = events
        .iter()
        .map(|event| event.ocsf.as_ref().map(serde_json::to_string).transpose())
        .collect::<Result<_, _>>()?;
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from_iter_values(
            events.iter().map(|e| &e.event_id),
        )),
        Arc::new(StringArray::from_iter_values(
            events.iter().map(|e| &e.source_id),
        )),
        Arc::new(StringArray::from_iter_values(
            events.iter().map(|e| &e.vendor),
        )),
        Arc::new(Int64Array::from_iter_values(
            events.iter().map(|e| e.received.timestamp_millis()),
        )),
        Arc::new(Int64Array::from_iter(
            events
                .iter()
                .map(|e| e.event_time.map(|time| time.timestamp_millis())),
        )),
        Arc::new(StringArray::from_iter_values(
            events.iter().map(|e| &e.time_basis),
        )),
        Arc::new(StringArray::from_iter_values(
            events.iter().map(|e| &e.status),
        )),
        Arc::new(UInt32Array::from_iter(events.iter().map(|e| e.class_uid))),
        Arc::new(UInt32Array::from_iter(events.iter().map(|e| e.severity_id))),
        Arc::new(StringArray::from_iter(
            events.iter().map(|e| e.disposition.as_deref()),
        )),
        Arc::new(StringArray::from_iter(
            events.iter().map(|e| e.source_ip.as_deref()),
        )),
        Arc::new(StringArray::from_iter(
            events.iter().map(|e| e.destination_ip.as_deref()),
        )),
        Arc::new(UInt64Array::from_iter(events.iter().map(|e| e.bytes_total))),
        Arc::new(StringArray::from_iter_values(
            events.iter().map(|e| &e.release_id),
        )),
        Arc::new(StringArray::from_iter_values(
            events.iter().map(|e| &e.raw_ref.segment_id),
        )),
        Arc::new(StringArray::from_iter_values(
            events.iter().map(|e| &e.raw_ref.sha256),
        )),
        Arc::new(UInt64Array::from_iter_values(
            events.iter().map(|e| e.raw_ref.bytes as u64),
        )),
        Arc::new(StringArray::from_iter(ocsf.iter().map(Option::as_deref))),
    ];
    let batch = RecordBatch::try_new(schema.clone(), columns)?;
    let properties = WriterProperties::builder()
        .set_compression(Compression::ZSTD(Default::default()))
        .build();
    let mut file = Vec::new();
    let mut writer = ArrowWriter::try_new(&mut file, schema, Some(properties))?;
    writer.write(&batch)?;
    writer.close()?;
    Ok(file.into())
}

pub async fn read_projection(state: &State, key: &str) -> Result<Vec<Event>> {
    use std::io::Read;
    let data = state.blobs.get(key).await?;
    tokio::task::spawn_blocking(move || {
        let cap = 96 * 1024 * 1024;
        let mut text = Vec::new();
        zstd::stream::read::Decoder::new(data.as_ref())?
            .take(cap + 1)
            .read_to_end(&mut text)?;
        ensure!(
            text.len() as u64 <= cap,
            "projection exceeds the decode limit"
        );
        text.split(|&byte| byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).context("invalid projection record"))
            .collect()
    })
    .await?
}

pub async fn compact(state: &State, dataset: &str, limit: usize) -> Result<serde_json::Value> {
    ensure!(
        (2000..=100000).contains(&limit),
        "compaction requires a row limit between 2000 and 100000"
    );
    let dataset = crate::replay::resolve(state, dataset).await?;
    let mut transaction = state.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(&dataset)
        .execute(&mut *transaction)
        .await?;
    let candidates: Vec<(i64, String, i32)> = sqlx::query_as(
        "SELECT id,projection_key,event_count FROM jobs WHERE dataset=$1 AND event_count>0 AND lake_key IS NOT NULL
         AND NOT EXISTS (SELECT 1 FROM compact_members WHERE compact_members.job_id=jobs.id)
         ORDER BY id LIMIT 2000")
        .bind(&dataset).fetch_all(&mut *transaction).await?;
    let mut selected = Vec::new();
    let mut total = 0;
    for (id, projection, rows) in candidates {
        if total + rows as usize > limit {
            break;
        }
        total += rows as usize;
        selected.push((id, projection));
    }
    if selected.len() < 2 {
        return Ok(serde_json::json!({"compacted":false,"eligible_files":selected.len()}));
    }

    let mut events = Vec::with_capacity(total);
    for (_, key) in &selected {
        events.extend(read_projection(state, key).await?);
    }
    ensure!(events.len() == total, "compaction row count mismatch");
    let data = parquet(&events)?;
    let reader =
        parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(data.clone())?
            .build()?;
    let mut checked = 0;
    for batch in reader {
        let batch = batch?;
        let ids = batch
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .context("invalid compacted IDs")?;
        let digests = batch
            .column(15)
            .as_any()
            .downcast_ref::<StringArray>()
            .context("invalid compacted raw hashes")?;
        for index in 0..batch.num_rows() {
            ensure!(
                ids.value(index) == events[checked].event_id
                    && digests.value(index) == events[checked].raw_ref.sha256,
                "compaction changed capture identity"
            );
            checked += 1;
        }
    }
    ensure!(checked == total, "compaction readback count mismatch");
    let members: Vec<_> = selected.iter().map(|(id, _)| *id).collect();
    let digest = crate::model::sha256(&serde_json::to_vec(&(&dataset, &members))?);
    let id = format!("compact-{}", &digest[..40]);
    let key = format!("compactions/v1/{dataset}/{id}.parquet");
    state.blobs.put(&key, data).await?;
    sqlx::query("INSERT INTO compactions (id,dataset,lake_key,event_count) VALUES ($1,$2,$3,$4)")
        .bind(&id)
        .bind(&dataset)
        .bind(&key)
        .bind(total as i32)
        .execute(&mut *transaction)
        .await?;
    sqlx::query(
        "INSERT INTO compact_members (job_id,compaction_id) SELECT unnest($1::bigint[]),$2",
    )
    .bind(&members)
    .bind(&id)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(serde_json::json!({"compacted":true,"file":id,"input_files":members.len(),"rows":total}))
}
