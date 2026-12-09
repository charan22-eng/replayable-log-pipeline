use std::{
    io::SeekFrom,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use axum::body::Body;
use bytes::{Bytes, BytesMut};
use futures_util::StreamExt;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::{
    io::{
        AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWriteExt,
        BufReader,
    },
    net::{TcpListener, UdpSocket},
    sync::Semaphore,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{RootCertStore, ServerConfig, server::WebPkiClientVerifier},
};
use uuid::Uuid;

use crate::{
    archive,
    blob::Blobs,
    broker::Producer,
    db::State,
    model::{EventId, FileRange, Frame, Source, sha256},
};

#[derive(Default)]
pub struct Counters {
    pub udp_received: AtomicU64,
    pub udp_dropped: AtomicU64,
    pub frame_rejected: AtomicU64,
    pub admitted: AtomicU64,
}

#[derive(Clone)]
pub struct Admission {
    pub state: State,
    producer: Producer,
    pub max: usize,
    allowed: Arc<AtomicBool>,
    pub counters: Arc<Counters>,
}

impl Admission {
    pub fn new(state: State) -> Result<Self> {
        let max: usize = crate::setting("ULPF_MAX_FRAME_BYTES", "262144").parse()?;
        ensure!(
            (1..=512 * 1024).contains(&max),
            "frame limit must be between 1 and 524288 bytes"
        );
        let max_lag: i64 = crate::setting("ULPF_MAX_ARCHIVE_LAG", "200000").parse()?;
        let disk_reserve: u64 = crate::setting("ULPF_DISK_RESERVE_BYTES", "1073741824").parse()?;
        let allowed = Arc::new(AtomicBool::new(false));
        let monitor = allowed.clone();
        let background = state.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            loop {
                tick.tick().await;
                let capacity_ok = match &background.blobs {
                    Blobs::Local(root) => fs2::available_space(root)
                        .map(|bytes| bytes >= disk_reserve)
                        .unwrap_or(false),
                    Blobs::S3(_) => true,
                };
                let active = matches!(archive::lag(&background.db).await,
                    Ok((lag, true)) if lag <= max_lag)
                    && capacity_ok;
                monitor.store(active, Ordering::Relaxed);
            }
        });
        Ok(Self {
            producer: Producer::new(state.stream)?,
            state,
            max,
            allowed,
            counters: Arc::default(),
        })
    }

    pub fn accepting(&self) -> bool {
        self.allowed.load(Ordering::Relaxed)
    }

    pub async fn send(&self, frame: Frame) -> Result<EventId> {
        ensure!(
            frame.bytes <= self.max,
            "frame exceeds configured byte limit"
        );
        ensure!(self.accepting(), "archive backpressure active");
        let result = self.producer.send(&frame).await?;
        self.counters.admitted.fetch_add(1, Ordering::Relaxed);
        Ok(result)
    }

    async fn network_source(
        &self,
        peer: SocketAddr,
        fingerprint: Option<&str>,
    ) -> Result<Option<Source>> {
        let source: Option<sqlx::types::Json<Source>> = if let Some(hash) = fingerprint {
            sqlx::query_scalar(
                "SELECT profile FROM sources WHERE profile->>'certificate_sha256'=$1",
            )
            .bind(hash)
            .fetch_optional(&self.state.db)
            .await?
        } else {
            sqlx::query_scalar("SELECT profile FROM sources WHERE profile->>'peer_ip'=$1")
                .bind(peer.ip().to_string())
                .fetch_optional(&self.state.db)
                .await?
        };
        Ok(source.map(|entry| entry.0))
    }
}

#[derive(Clone, Copy)]
enum Transport {
    Line,
    Octet,
    Tls,
}

pub async fn listen(admission: Admission) -> Result<()> {
    let udp = crate::setting("ULPF_UDP_ADDR", "0.0.0.0:1514");
    let tcp = crate::setting("ULPF_TCP_ADDR", "0.0.0.0:1514");
    let octet = crate::setting("ULPF_OCTET_ADDR", "0.0.0.0:1601");
    let tls = std::env::var("ULPF_TLS_ADDR").ok();
    let socket = UdpSocket::bind(&udp).await?;
    let line_listener = TcpListener::bind(&tcp).await?;
    let octet_listener = TcpListener::bind(&octet).await?;
    let tls_bind = async {
        if let Some(tls) = tls {
            let acceptor = tls_config()?;
            stream_listener(
                admission.clone(),
                TcpListener::bind(&tls).await?,
                Transport::Tls,
                Some(acceptor),
            )
            .await
        } else {
            std::future::pending::<Result<()>>().await
        }
    };
    tracing::info!(%udp, %tcp, %octet, "Syslog collectors running");
    tokio::try_join!(
        udp_listener(admission.clone(), socket),
        stream_listener(admission.clone(), line_listener, Transport::Line, None),
        stream_listener(admission.clone(), octet_listener, Transport::Octet, None),
        tls_bind
    )?;
    Ok(())
}

async fn udp_listener(admission: Admission, socket: UdpSocket) -> Result<()> {
    let mut buffer = vec![0; 65536];
    let slots = Arc::new(Semaphore::new(256));
    loop {
        let (length, peer) = socket.recv_from(&mut buffer).await?;
        admission
            .counters
            .udp_received
            .fetch_add(1, Ordering::Relaxed);
        let Ok(permit) = slots.clone().try_acquire_owned() else {
            admission
                .counters
                .udp_dropped
                .fetch_add(1, Ordering::Relaxed);
            continue;
        };
        let payload = buffer[..length].to_vec();
        let collector = admission.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let result = async {
                let source = collector
                    .network_source(peer, None)
                    .await?
                    .context("unregistered UDP peer")?;
                let mut frame = Frame::new(source, "udp", "datagram", payload);
                frame.peer = Some(peer.to_string());
                collector.send(frame).await
            }
            .await;
            if result.is_err() {
                collector
                    .counters
                    .udp_dropped
                    .fetch_add(1, Ordering::Relaxed);
            }
        });
    }
}

async fn stream_listener(
    admission: Admission,
    listener: TcpListener,
    kind: Transport,
    tls: Option<TlsAcceptor>,
) -> Result<()> {
    let slots = Arc::new(Semaphore::new(256));
    loop {
        let (stream, peer) = listener.accept().await?;
        let Ok(permit) = slots.clone().try_acquire_owned() else {
            admission
                .counters
                .frame_rejected
                .fetch_add(1, Ordering::Relaxed);
            continue;
        };
        let collector = admission.clone();
        let tls = tls.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let result = async {
                if let Some(acceptor) = tls {
                    let stream =
                        tokio::time::timeout(Duration::from_secs(10), acceptor.accept(stream))
                            .await??;
                    let certificate = stream
                        .get_ref()
                        .1
                        .peer_certificates()
                        .and_then(|list| list.first())
                        .context("missing client certificate")?;
                    let digest = sha256(certificate.as_ref());
                    let source = collector
                        .network_source(peer, Some(&digest))
                        .await?
                        .context("unregistered certificate")?;
                    stream_frames(&collector, stream, source, peer, kind).await
                } else {
                    let source = collector
                        .network_source(peer, None)
                        .await?
                        .context("unregistered TCP peer")?;
                    stream_frames(&collector, stream, source, peer, kind).await
                }
            }
            .await;
            if let Err(error) = result {
                collector
                    .counters
                    .frame_rejected
                    .fetch_add(1, Ordering::Relaxed);
                tracing::debug!(reason = %error, "Syslog connection closed");
            }
        });
    }
}

async fn stream_frames(
    admission: &Admission,
    stream: impl AsyncRead + Unpin,
    source: Source,
    peer: SocketAddr,
    transport: Transport,
) -> Result<()> {
    let mut reader = BufReader::new(stream);
    loop {
        while !admission.accepting() {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let Some((data, framing)) = tokio::time::timeout(Duration::from_secs(30), async {
            match transport {
                Transport::Line => {
                    let Some(mut data) = delimited(&mut reader, b'\n', admission.max + 2).await?
                    else {
                        return Ok(None);
                    };
                    let framing = if data.ends_with(b"\r\n") {
                        data.truncate(data.len() - 2);
                        "line-crlf".into()
                    } else {
                        data.pop();
                        "line-lf".into()
                    };
                    Ok::<_, anyhow::Error>(Some((data, framing)))
                }
                Transport::Octet | Transport::Tls => {
                    let Some(prefix) = delimited(&mut reader, b' ', 10).await? else {
                        return Ok(None);
                    };
                    let raw = std::str::from_utf8(&prefix[..prefix.len() - 1])?;
                    ensure!(
                        !raw.is_empty()
                            && raw.as_bytes()[0] != b'0'
                            && raw.bytes().all(|b| b.is_ascii_digit()),
                        "invalid octet count"
                    );
                    let size = raw.parse::<usize>()?;
                    ensure!(size <= admission.max, "frame exceeds configured byte limit");
                    let mut data = vec![0; size];
                    reader.read_exact(&mut data).await?;
                    Ok(Some((data, format!("octet:{raw}"))))
                }
            }
        })
        .await??
        else {
            return Ok(());
        };
        let mut frame = Frame::new(
            source.clone(),
            if matches!(transport, Transport::Tls) {
                "tls"
            } else {
                "tcp"
            },
            &framing,
            data,
        );
        frame.peer = Some(peer.to_string());
        admission.send(frame).await?;
    }
}

async fn delimited(
    reader: &mut (impl AsyncBufRead + Unpin),
    delimiter: u8,
    max: usize,
) -> Result<Option<Vec<u8>>> {
    let mut result = Vec::new();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            ensure!(result.is_empty(), "incomplete frame at end of stream");
            return Ok(None);
        }
        let position = available.iter().position(|byte| *byte == delimiter);
        let count = position.map_or(available.len(), |position| position + 1);
        ensure!(
            result.len() + count <= max,
            "frame exceeds configured byte limit"
        );
        result.extend_from_slice(&available[..count]);
        reader.consume(count);
        if position.is_some() {
            return Ok(Some(result));
        }
    }
}

fn tls_config() -> Result<TlsAcceptor> {
    fn open(name: &str) -> Result<std::io::BufReader<std::fs::File>> {
        Ok(std::io::BufReader::new(std::fs::File::open(
            std::env::var(name)?,
        )?))
    }
    let mut roots = RootCertStore::empty();
    for certificate in rustls_pemfile::certs(&mut open("ULPF_TLS_CA")?) {
        roots.add(certificate?)?;
    }
    let verifier = WebPkiClientVerifier::builder(Arc::new(roots)).build()?;
    let chain =
        rustls_pemfile::certs(&mut open("ULPF_TLS_CERT")?).collect::<Result<Vec<_>, _>>()?;
    let key =
        rustls_pemfile::private_key(&mut open("ULPF_TLS_KEY")?)?.context("missing server key")?;
    let tls = ServerConfig::builder()
        .with_client_cert_verifier(verifier)
        .with_single_cert(chain, key)?;
    Ok(TlsAcceptor::from(Arc::new(tls)))
}

#[derive(Serialize)]
pub struct ImportReceipt {
    pub import_id: Uuid,
    pub sha256: String,
    pub bytes: u64,
    pub admitted: usize,
    pub rejected: usize,
    pub first_event_id: Option<String>,
    pub last_event_id: Option<String>,
    pub error: Option<String>,
}

pub async fn import(
    admission: &Admission,
    source: Source,
    framing: &str,
    body: Body,
) -> Result<ImportReceipt> {
    ensure!(
        matches!(framing, "line" | "csv" | "whole"),
        "use line, csv, or whole file framing"
    );
    ensure!(admission.accepting(), "archive backpressure active");
    let id = Uuid::new_v4();
    let mut hasher = Sha256::new();
    let mut chunks = Vec::new();
    let mut byte_count = 0_u64;
    let mut stream = body.into_data_stream();
    let mut chunk = BytesMut::with_capacity(4 * 1024 * 1024);
    let temporary = tempfile::tempfile()?;
    let mut staged = tokio::fs::File::from_std(temporary);
    let max_import: u64 = crate::setting("ULPF_MAX_IMPORT_BYTES", "268435456").parse()?;
    while let Some(next) = stream.next().await {
        let bytes = next?;
        byte_count += bytes.len() as u64;
        ensure!(
            byte_count <= max_import,
            "file exceeds configured import limit"
        );
        hasher.update(&bytes);
        staged.write_all(&bytes).await?;
        chunk.extend_from_slice(&bytes);
        while chunk.len() >= 4 * 1024 * 1024 {
            let part = chunk.split_to(4 * 1024 * 1024).freeze();
            store_chunk(&admission.state, id, &mut chunks, part).await?;
        }
    }
    if !chunk.is_empty() {
        store_chunk(&admission.state, id, &mut chunks, chunk.freeze()).await?;
    }
    let digest = hex::encode(hasher.finalize());
    sqlx::query(
        "INSERT INTO imports (id,source_id,sha256,byte_count,chunks) VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(id)
    .bind(&source.id)
    .bind(&digest)
    .bind(byte_count as i64)
    .bind(sqlx::types::Json(chunks))
    .execute(&admission.state.db)
    .await?;

    let mut receipt = ImportReceipt {
        import_id: id,
        sha256: digest,
        bytes: byte_count,
        admitted: 0,
        rejected: 0,
        first_event_id: None,
        last_event_id: None,
        error: None,
    };
    staged.seek(SeekFrom::Start(0)).await?;
    let mut reader = BufReader::new(staged);
    while let Some(record) = import_record(&mut reader, framing, admission.max).await? {
        if let Some(data) = record.data {
            let mut frame = Frame::new(source.clone(), "file", record.framing, data);
            frame.file = Some(FileRange {
                import_id: id,
                start: record.start,
                end: record.end,
            });
            match admission.send(frame).await {
                Ok(id) => {
                    let id = id.to_string();
                    receipt.first_event_id.get_or_insert_with(|| id.clone());
                    receipt.last_event_id = Some(id);
                    receipt.admitted += 1;
                }
                Err(_) => {
                    receipt.rejected += 1;
                    receipt.error = Some(format!(
                        "capture interrupted at byte {}; complete file is archived",
                        record.start
                    ));
                    break;
                }
            }
        } else {
            receipt.rejected += 1;
        }
        if framing == "whole" {
            break;
        }
    }
    Ok(receipt)
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct ImportChunk {
    pub key: String,
    pub sha256: String,
    pub bytes: usize,
}

async fn store_chunk(
    state: &State,
    id: Uuid,
    manifest: &mut Vec<ImportChunk>,
    bytes: Bytes,
) -> Result<()> {
    let key = format!("imports/v1/{id}/{:08}.bin", manifest.len());
    let size = bytes.len();
    let sha256 = state.blobs.put(&key, bytes).await?;
    manifest.push(ImportChunk {
        key,
        sha256,
        bytes: size,
    });
    Ok(())
}

struct FileRecord {
    data: Option<Vec<u8>>,
    framing: &'static str,
    start: u64,
    end: u64,
}

async fn import_record(
    reader: &mut BufReader<tokio::fs::File>,
    framing: &str,
    max: usize,
) -> Result<Option<FileRecord>> {
    let start = reader.stream_position().await?;
    if framing == "whole" {
        let mut data = Vec::new();
        reader.take(max as u64 + 1).read_to_end(&mut data).await?;
        let end = reader.stream_position().await?;
        if data.len() > max {
            return Ok(Some(FileRecord {
                data: None,
                framing: "whole",
                start,
                end,
            }));
        }
        return Ok(Some(FileRecord {
            data: Some(data),
            framing: "whole",
            start,
            end,
        }));
    }
    let mut data = Vec::new();
    let mut length = 0_usize;
    let mut quoted = false;
    let mut at_field_start = true;
    let mut closed = false;
    while !closed {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            break;
        }
        let mut consumed = 0;
        for &byte in available {
            consumed += 1;
            if framing == "csv" {
                if byte == b'"' && (quoted || at_field_start) {
                    quoted = !quoted;
                    // Immediately adjacent quotes re-open a quoted field.
                    at_field_start = !quoted;
                } else if !quoted {
                    at_field_start = byte == b',';
                }
            }
            if byte == b'\n' && !quoted {
                closed = true;
                break;
            }
        }
        if length <= max + 2 {
            let keep = consumed.min(max + 3 - length);
            data.extend_from_slice(&available[..keep]);
        }
        length += consumed;
        reader.consume(consumed);
    }
    if length == 0 {
        return Ok(None);
    }
    let mut label = if framing == "csv" { "csv" } else { "file-line" };
    if quoted {
        label = "csv-incomplete";
    }
    if framing == "line" && closed && data.len() == length {
        if data.ends_with(b"\r\n") {
            data.truncate(data.len() - 2);
            label = "file-line-crlf";
        } else {
            data.pop();
            label = "file-line-lf";
        }
    }
    let accepted = data.len() <= max && length <= max + 2;
    Ok(Some(FileRecord {
        data: accepted.then_some(data),
        framing: label,
        start,
        end: start + length as u64,
    }))
}

pub async fn import_chunks(state: &State, id: Uuid) -> Result<(String, Vec<ImportChunk>)> {
    let found: Option<(String, sqlx::types::Json<Vec<ImportChunk>>)> =
        sqlx::query_as("SELECT sha256,chunks FROM imports WHERE id=$1")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    match found {
        Some((sha, chunks)) => Ok((sha, chunks.0)),
        None => bail!("file import not found"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn refuses_truncation_on_network_stream() {
        let mut partial = BufReader::new(&b"complete\npartial"[..]);
        assert_eq!(
            delimited(&mut partial, b'\n', 64).await.unwrap().unwrap(),
            b"complete\n"
        );
        assert!(delimited(&mut partial, b'\n', 64).await.is_err());
        let mut overlong = BufReader::new(&b"abcd\n"[..]);
        assert!(delimited(&mut overlong, b'\n', 3).await.is_err());
    }
}
