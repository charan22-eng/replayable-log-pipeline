use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use sqlx::{FromRow, PgPool, postgres::PgPoolOptions};
use uuid::Uuid;

use crate::{
    blob::Blobs,
    model::{ENGINE, EventId, Source},
    parser::{Bundle, release_digest},
};

#[derive(Clone)]
pub struct State {
    pub db: PgPool,
    pub blobs: Blobs,
    pub stream: Uuid,
    pub http: reqwest::Client,
}

#[derive(Clone, Debug, FromRow)]
pub struct Segment {
    pub id: String,
    pub partition_id: i32,
    pub start_offset: i64,
    pub end_offset: i64,
    pub blob_key: String,
    pub sha256: String,
    pub first_received: DateTime<Utc>,
    pub last_received: DateTime<Utc>,
    pub record_count: i32,
}

#[derive(Clone, Debug, FromRow)]
pub struct Job {
    pub id: i64,
    pub segment_id: String,
    pub dataset: String,
    pub release_id: String,
    pub replay_id: Option<Uuid>,
    pub lease_token: Uuid,
    pub attempts: i32,
    pub lake_key: Option<String>,
    pub search_done: bool,
}

#[derive(Clone, Debug, FromRow)]
pub struct Release {
    pub id: String,
    pub engine: String,
    pub packs: sqlx::types::Json<Bundle>,
}

impl State {
    pub async fn open() -> Result<Self> {
        let connect = crate::setting("ULPF_DATABASE_URL", "postgresql://ulpf:ulpf@localhost/ulpf");
        let db = PgPoolOptions::new()
            .max_connections(12)
            .connect(&connect)
            .await
            .context("connecting to the manifest database")?;
        sqlx::migrate!().run(&db).await?;
        sqlx::query("INSERT INTO pipeline (stream_id) VALUES ($1) ON CONFLICT DO NOTHING")
            .bind(Uuid::new_v4())
            .execute(&db)
            .await?;
        let stream = sqlx::query_scalar("SELECT stream_id FROM pipeline")
            .fetch_one(&db)
            .await?;
        let state = Self {
            db,
            stream,
            blobs: Blobs::configured().await?,
            http: reqwest::Client::builder()
                .connect_timeout(std::time::Duration::from_secs(3))
                .timeout(std::time::Duration::from_secs(30))
                .build()?,
        };
        let bundle = Bundle::builtin()?;
        let release = state.store_release(&bundle).await?;
        sqlx::query("UPDATE pipeline SET active_release=$1 WHERE active_release IS NULL")
            .bind(release)
            .execute(&state.db)
            .await?;
        Ok(state)
    }

    pub async fn store_release(&self, bundle: &Bundle) -> Result<String> {
        let id = release_digest(bundle)?;
        sqlx::query(
            "INSERT INTO releases (id, engine, packs) VALUES ($1,$2,$3) ON CONFLICT DO NOTHING",
        )
        .bind(&id)
        .bind(ENGINE)
        .bind(sqlx::types::Json(bundle))
        .execute(&self.db)
        .await?;
        Ok(id)
    }

    pub async fn active_release(&self) -> Result<String> {
        Ok(sqlx::query_scalar("SELECT active_release FROM pipeline")
            .fetch_one(&self.db)
            .await?)
    }

    pub async fn release(&self, id: &str) -> Result<Release> {
        sqlx::query_as("SELECT id, engine, packs FROM releases WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .context("release not found")
    }

    pub async fn source(&self, id: &str) -> Result<Option<Source>> {
        let found: Option<sqlx::types::Json<Source>> =
            sqlx::query_scalar("SELECT profile FROM sources WHERE id=$1")
                .bind(id)
                .fetch_optional(&self.db)
                .await?;
        Ok(found.map(|record| record.0))
    }

    pub async fn sources(&self) -> Result<Vec<Source>> {
        let rows: Vec<sqlx::types::Json<Source>> =
            sqlx::query_scalar("SELECT profile FROM sources ORDER BY id")
                .fetch_all(&self.db)
                .await?;
        Ok(rows.into_iter().map(|row| row.0).collect())
    }

    pub async fn put_source(&self, source: &Source) -> Result<()> {
        source.validate()?;
        sqlx::query("INSERT INTO sources (id,profile) VALUES ($1,$2) ON CONFLICT (id) DO UPDATE SET profile=EXCLUDED.profile")
            .bind(&source.id).bind(sqlx::types::Json(source)).execute(&self.db).await?;
        Ok(())
    }

    pub async fn segment_for(&self, event: EventId) -> Result<Segment> {
        ensure!(event.stream == self.stream, "unknown capture stream");
        sqlx::query_as(
            "SELECT * FROM segments WHERE partition_id=$1 AND start_offset<=$2 AND end_offset>$2 AND verified
             ORDER BY start_offset DESC LIMIT 1")
            .bind(event.partition).bind(event.offset).fetch_optional(&self.db).await?
            .context("capture is awaiting archive or was not found")
    }

    pub async fn audit(&self, actor: &str, action: &str, subject: &str) -> Result<()> {
        sqlx::query("INSERT INTO audit (actor, action, subject) VALUES ($1,$2,$3)")
            .bind(actor)
            .bind(action)
            .bind(subject)
            .execute(&self.db)
            .await?;
        Ok(())
    }
}
