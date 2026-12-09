use std::{
    collections::{BTreeMap, HashMap},
    io::Read,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use rdkafka::{
    Message, Offset, TopicPartitionList,
    consumer::{Consumer, StreamConsumer},
};
use sqlx::{PgPool, Row};

use crate::{
    broker::{self, TOPIC},
    db::{Segment, State},
    model::{Capture, EventId, Frame, sha256},
};

const MAX_COUNT: usize = 2048;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_ENCODED: u64 = 32 * 1024 * 1024;
const MAX_AGE: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Batch {
    records: Vec<Capture>,
    started: Option<Instant>,
    bytes: usize,
    pending_end: Option<i64>,
}

pub async fn run(state: State) -> Result<()> {
    broker::ensure_topic().await?;
    let count: i32 = crate::setting("ULPF_KAFKA_PARTITIONS", "12").parse()?;
    let partitions = match std::env::var("ULPF_ARCHIVE_PARTITIONS") {
        Ok(list) => list
            .split(',')
            .map(|n| Ok(n.trim().parse::<i32>()?))
            .collect::<Result<Vec<_>>>()?,
        Err(_) => (0..count).collect(),
    };
    let mut batches = HashMap::new();
    let mut assignment = TopicPartitionList::new();
    for partition in partitions {
        ensure!(
            partition >= 0 && partition < count,
            "archive assignment outside configured partitions"
        );
        sqlx::query("INSERT INTO checkpoints (partition_id,next_offset) VALUES ($1,0) ON CONFLICT DO NOTHING")
            .bind(partition).execute(&state.db).await?;
        let next: i64 =
            sqlx::query_scalar("SELECT next_offset FROM checkpoints WHERE partition_id=$1")
                .bind(partition)
                .fetch_one(&state.db)
                .await?;
        let pending: Option<i64> = sqlx::query_scalar(
            "SELECT end_offset FROM segments WHERE partition_id=$1 AND start_offset=$2 AND NOT verified")
            .bind(partition).bind(next).fetch_optional(&state.db).await?;
        assignment.add_partition_offset(TOPIC, partition, Offset::Offset(next))?;
        batches.insert(
            partition,
            Batch {
                pending_end: pending,
                ..Batch::default()
            },
        );
    }
    ensure!(!batches.is_empty(), "archive assignment is empty");
    let consumer: StreamConsumer = broker::config()
        .set("group.id", "ulpf-archive-v1")
        .set("enable.auto.commit", "false")
        .set("enable.auto.offset.store", "false")
        .set("auto.offset.reset", "error")
        .create()?;
    consumer.assign(&assignment)?;
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut heartbeat = Instant::now() - Duration::from_secs(5);
    tracing::info!(partitions = batches.len(), "archive consumer running");
    loop {
        tokio::select! {
            message = consumer.recv() => {
                let message = message?;
                let partition = message.partition();
                let batch = batches.get_mut(&partition).context("received an unassigned partition")?;
                let frame: Frame = rmp_serde::from_slice(message.payload().context("missing capture value")?)?;
                frame.verify()?;
                if batch.pending_end.is_none() && !batch.records.is_empty() && batch.bytes + frame.bytes > MAX_BYTES {
                    flush(&state, partition, batch).await?;
                }
                batch.started.get_or_insert_with(Instant::now);
                batch.bytes += frame.bytes;
                batch.records.push(Capture { offset: message.offset(), frame });
                let ready = match batch.pending_end {
                    Some(end) => {
                        ensure!(message.offset() < end, "missed reserved archive boundary");
                        message.offset() + 1 == end
                    }
                    None => batch.records.len() >= MAX_COUNT || batch.bytes >= MAX_BYTES,
                };
                if ready { flush(&state, partition, batch).await?; }
            }
            _ = tick.tick() => {
                for (&partition, batch) in &mut batches {
                    if batch.pending_end.is_none() && batch.started.is_some_and(|start| start.elapsed() >= MAX_AGE) {
                        flush(&state, partition, batch).await?;
                    }
                }
                if heartbeat.elapsed() >= Duration::from_secs(2) {
                    update_lag(&state, &consumer, batches.keys().copied().collect()).await?;
                    heartbeat = Instant::now();
                }
            }
        }
    }
}

async fn update_lag(state: &State, consumer: &StreamConsumer, partitions: Vec<i32>) -> Result<()> {
    // Partition watermarks are updated by fetches; querying the broker also accounts for idle partitions.
    let mut highs = BTreeMap::new();
    for partition in partitions {
        let (_, high) = consumer.fetch_watermarks(TOPIC, partition, Duration::from_secs(1))?;
        highs.insert(partition, high);
    }
    let mut transaction = state.db.begin().await?;
    for (partition, high) in highs {
        sqlx::query(
            "UPDATE checkpoints SET broker_high=$2, checked_at=now() WHERE partition_id=$1",
        )
        .bind(partition)
        .bind(high)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(())
}

async fn flush(state: &State, partition: i32, batch: &mut Batch) -> Result<()> {
    let records = std::mem::take(&mut batch.records);
    let first = records.first().context("empty archive batch")?.offset;
    let end = records.last().unwrap().offset + 1;
    ensure!(
        records
            .windows(2)
            .all(|pair| pair[0].offset + 1 == pair[1].offset),
        "noncontiguous capture offsets"
    );
    let first_received = records
        .iter()
        .map(|record| record.frame.received)
        .min()
        .unwrap();
    let last_received = records
        .iter()
        .map(|record| record.frame.received)
        .max()
        .unwrap();
    let record_count = records.len() as i32;
    let encoded = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
        Ok(zstd::bulk::compress(
            &rmp_serde::to_vec_named(&records)?,
            3,
        )?)
    })
    .await??;
    let id = format!("{}_{}_{:020}", state.stream, partition, first);
    let key = format!(
        "raw/v1/{}/{partition}/{first:020}.msgpack.zst",
        state.stream
    );
    let digest = sha256(&encoded);

    let mut transaction = state.db.begin().await?;
    let checkpoint: i64 =
        sqlx::query_scalar("SELECT next_offset FROM checkpoints WHERE partition_id=$1 FOR UPDATE")
            .bind(partition)
            .fetch_one(&mut *transaction)
            .await?;
    ensure!(
        checkpoint == first,
        "archive checkpoint mismatch for partition {partition}: expected {checkpoint}, read {first}"
    );
    let reservation: (i64, String) = sqlx::query_as(
        "INSERT INTO segments (id,partition_id,start_offset,end_offset,blob_key,sha256,first_received,last_received,record_count)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)
         ON CONFLICT (partition_id,start_offset) DO UPDATE SET id=segments.id
         RETURNING end_offset,sha256")
        .bind(&id).bind(partition).bind(first).bind(end).bind(&key).bind(&digest)
        .bind(first_received).bind(last_received).bind(record_count).fetch_one(&mut *transaction).await?;
    ensure!(
        reservation == (end, digest.clone()),
        "archive reservation does not match repeated capture"
    );
    transaction.commit().await?;

    state.blobs.put(&key, Bytes::from(encoded)).await?;

    if std::env::var_os("ULPF_TEST_FAIL_AFTER_ARCHIVE_WRITE").is_some() {
        anyhow::bail!("test interruption before archive checkpoint commit");
    }

    let mut transaction = state.db.begin().await?;
    let checkpoint: i64 =
        sqlx::query_scalar("SELECT next_offset FROM checkpoints WHERE partition_id=$1 FOR UPDATE")
            .bind(partition)
            .fetch_one(&mut *transaction)
            .await?;
    ensure!(
        checkpoint == first,
        "competing archive commit for partition {partition}"
    );
    let release: String = sqlx::query_scalar("SELECT active_release FROM pipeline FOR SHARE")
        .fetch_one(&mut *transaction)
        .await?;
    sqlx::query("UPDATE segments SET verified=true WHERE id=$1")
        .bind(&id)
        .execute(&mut *transaction)
        .await?;
    sqlx::query("INSERT INTO jobs (segment_id,dataset,release_id) VALUES ($1,'live',$2) ON CONFLICT DO NOTHING")
        .bind(&id).bind(release).execute(&mut *transaction).await?;
    sqlx::query("UPDATE checkpoints SET next_offset=$2 WHERE partition_id=$1")
        .bind(partition)
        .bind(end)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    *batch = Batch::default();
    Ok(())
}

pub async fn read_segment(state: &State, segment: &Segment) -> Result<Vec<Capture>> {
    let encoded = state.blobs.get(&segment.blob_key).await?;
    ensure!(
        sha256(&encoded) == segment.sha256,
        "archive segment checksum mismatch"
    );
    let entries = tokio::task::spawn_blocking(move || -> Result<Vec<Capture>> {
        let mut raw = Vec::new();
        zstd::stream::read::Decoder::new(encoded.as_ref())?
            .take(MAX_ENCODED + 1)
            .read_to_end(&mut raw)?;
        ensure!(
            raw.len() as u64 <= MAX_ENCODED,
            "archive segment exceeds the decode limit"
        );
        Ok(rmp_serde::from_slice(&raw)?)
    })
    .await??;
    ensure!(
        entries.len() == segment.record_count as usize
            && entries
                .first()
                .is_some_and(|item| item.offset == segment.start_offset)
            && entries
                .last()
                .is_some_and(|item| item.offset + 1 == segment.end_offset)
            && entries
                .windows(2)
                .all(|pair| pair[0].offset + 1 == pair[1].offset),
        "archive manifest position mismatch"
    );
    for entry in &entries {
        ensure!(
            entry.frame.received.timestamp_micros() >= segment.first_received.timestamp_micros()
                && entry.frame.received.timestamp_micros()
                    <= segment.last_received.timestamp_micros(),
            "archive time range mismatch"
        );
        entry.frame.verify()?;
    }
    Ok(entries)
}

pub async fn frame_for(state: &State, id: EventId) -> Result<(Segment, Frame)> {
    let segment = state.segment_for(id).await?;
    let frame = read_segment(state, &segment)
        .await?
        .into_iter()
        .find(|entry| entry.offset == id.offset)
        .map(|entry| entry.frame)
        .context("archive record is missing")?;
    Ok((segment, frame))
}

pub async fn lag(db: &PgPool) -> Result<(i64, bool)> {
    let row = sqlx::query(
        "SELECT COALESCE(SUM(GREATEST(broker_high-next_offset,0)),0)::bigint AS waiting,
         COALESCE(BOOL_AND(checked_at > now() - interval '15 seconds'), false) AS healthy FROM checkpoints")
        .fetch_one(db).await?;
    Ok((row.try_get("waiting")?, row.try_get("healthy")?))
}
