use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub const VERSION: &str = "1.9.0";
pub const ENGINE: &str = env!("ULPF_ENGINE_FINGERPRINT");

pub fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Source {
    pub id: String,
    pub label: String,
    pub vendor: String,
    pub pack: Option<String>,
    pub timezone: String,
    pub peer_ip: Option<std::net::IpAddr>,
    pub certificate_sha256: Option<String>,
}

impl Default for Source {
    fn default() -> Self {
        Self {
            id: String::new(),
            label: String::new(),
            vendor: String::new(),
            pack: None,
            timezone: "UTC".into(),
            peer_ip: None,
            certificate_sha256: None,
        }
    }
}

impl Source {
    pub fn validate(&self) -> Result<()> {
        ensure!(valid_name(&self.id), "invalid source identifier");
        ensure!(
            self.label.len() <= 128 && self.vendor.len() <= 128,
            "source labels exceed 128 bytes"
        );
        self.timezone
            .parse::<chrono_tz::Tz>()
            .context("unknown IANA timezone")?;
        if let Some(pack) = &self.pack {
            ensure!(valid_name(pack), "invalid pack identifier");
        }
        if let Some(digest) = &self.certificate_sha256 {
            ensure!(
                digest.len() == 64 && hex::decode(digest).is_ok(),
                "certificate fingerprint must be SHA-256 hex"
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Frame {
    pub wire_version: u8,
    pub received: DateTime<Utc>,
    pub source: Source,
    pub transport: String,
    pub peer: Option<String>,
    pub framing: String,
    pub claim: Option<String>,
    pub file: Option<FileRange>,
    pub bytes: usize,
    pub sha256: String,
    #[serde(with = "serde_bytes")]
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn new(source: Source, transport: &str, framing: &str, payload: Vec<u8>) -> Self {
        Self {
            wire_version: 1,
            received: DateTime::from_timestamp_micros(Utc::now().timestamp_micros())
                .expect("current UTC time fits the manifest precision"),
            source,
            transport: transport.into(),
            peer: None,
            framing: framing.into(),
            claim: None,
            file: None,
            bytes: payload.len(),
            sha256: sha256(&payload),
            payload,
        }
    }

    pub fn verify(&self) -> Result<()> {
        ensure!(self.wire_version == 1, "unsupported capture version");
        ensure!(
            self.bytes == self.payload.len() && self.sha256 == sha256(&self.payload),
            "capture checksum mismatch"
        );
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileRange {
    pub import_id: Uuid,
    pub start: u64,
    pub end: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Capture {
    pub offset: i64,
    pub frame: Frame,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct EventId {
    pub stream: Uuid,
    pub partition: i32,
    pub offset: i64,
}

impl std::fmt::Display for EventId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}_{}_{}", self.stream, self.partition, self.offset)
    }
}

impl std::str::FromStr for EventId {
    type Err = anyhow::Error;

    fn from_str(id: &str) -> Result<Self> {
        let (stream, rest) = id.split_once('_').context("invalid event ID")?;
        let (partition, offset) = rest.split_once('_').context("invalid event ID")?;
        let id = Self {
            stream: stream.parse()?,
            partition: partition.parse()?,
            offset: offset.parse()?,
        };
        ensure!(
            id.partition >= 0 && id.offset >= 0,
            "negative event position"
        );
        Ok(id)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RawRef {
    pub segment_id: String,
    pub sha256: String,
    pub bytes: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Trace {
    pub rule: String,
    pub input: String,
    pub target: String,
    pub transform: String,
    pub state: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Event {
    pub envelope_version: u8,
    pub event_id: String,
    pub source_id: String,
    pub vendor: String,
    pub received: DateTime<Utc>,
    pub event_time: Option<DateTime<Utc>>,
    pub source_timestamp: Option<String>,
    pub time_basis: String,
    pub raw_ref: RawRef,
    pub status: String,
    pub diagnostics: Vec<String>,
    pub release_id: String,
    pub parser: Option<String>,
    pub class_uid: Option<u32>,
    pub severity_id: Option<u32>,
    pub disposition: Option<String>,
    pub source_ip: Option<String>,
    pub destination_ip: Option<String>,
    pub bytes_total: Option<u64>,
    pub ocsf: Option<Value>,
    pub lineage: Vec<Trace>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    #[serde(default)]
    pub sources: Vec<String>,
    pub from: Option<DateTime<Utc>>,
    pub until: Option<DateTime<Utc>>,
}

impl Selection {
    pub fn includes(&self, frame: &Frame) -> bool {
        (self.sources.is_empty() || self.sources.contains(&frame.source.id))
            && self.from.is_none_or(|from| frame.received >= from)
            && self.until.is_none_or(|until| frame.received < until)
    }
}
