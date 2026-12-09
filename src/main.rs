mod api;
mod archive;
mod blob;
mod broker;
mod db;
mod decode;
mod evidence;
mod ingest;
mod model;
mod parser;
mod replay;
mod search;
mod worker;

use std::{path::PathBuf, sync::atomic::Ordering};

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use clap::{Parser as CliParser, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{
    db::State,
    model::{EventId, Frame, Source},
};

fn setting(key: &str, fallback: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| fallback.to_owned())
}

#[derive(CliParser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Init,
    Serve,
    Collect,
    Archive,
    Worker,
    Demo {
        #[arg(long, default_value_t = 6)]
        repeat: usize,
        #[arg(long)]
        drift_only: bool,
    },
    Ingest {
        #[command(subcommand)]
        command: IngestCommand,
    },
    Pack {
        #[command(subcommand)]
        command: PackCommand,
    },
    Replay {
        #[command(subcommand)]
        command: ReplayCommand,
    },
    Evidence {
        #[command(subcommand)]
        command: EvidenceCommand,
    },
    Lake {
        #[command(subcommand)]
        command: LakeCommand,
    },
}

#[derive(Subcommand)]
enum IngestCommand {
    File {
        file: PathBuf,
        #[arg(long)]
        source: String,
        #[arg(long, default_value = "line")]
        framing: String,
    },
}

#[derive(Subcommand)]
enum PackCommand {
    Test {
        pack: PathBuf,
        #[arg(long)]
        fixture: Option<PathBuf>,
        #[arg(long, default_value = "normalized")]
        expect: String,
    },
}

#[derive(Subcommand)]
enum ReplayCommand {
    Start {
        #[arg(long)]
        candidate: String,
        #[arg(long)]
        baseline: Option<String>,
        #[arg(long)]
        source: Vec<String>,
        #[arg(long)]
        from: Option<chrono::DateTime<chrono::Utc>>,
        #[arg(long)]
        until: Option<chrono::DateTime<chrono::Utc>>,
    },
    Status {
        id: Uuid,
    },
}

#[derive(Subcommand)]
enum EvidenceCommand {
    Verify {
        file: PathBuf,
        #[arg(long)]
        trusted_key: Option<String>,
        #[arg(long)]
        output: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum LakeCommand {
    Compact {
        #[arg(long, default_value = "live")]
        dataset: String,
        #[arg(long, default_value_t = 25000)]
        rows: usize,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new(setting(
            "RUST_LOG",
            "ulpf=info",
        )))
        .with_writer(std::io::stderr)
        .init();
    match Cli::parse().command {
        Command::Init => {
            let state = State::open().await?;
            broker::ensure_topic().await?;
            println!("{{\"stream_id\":\"{}\"}}", state.stream);
        }
        Command::Serve => api::serve(State::open().await?).await?,
        Command::Collect => {
            let admission = ingest::Admission::new(State::open().await?)?;
            let counters = admission.counters.clone();
            let metrics = async {
                let server = axum::Router::new().route("/metrics", axum::routing::get(move || {
                    let counters = counters.clone();
                    async move { format!("ulpf_udp_received_total {}\nulpf_udp_dropped_total {}\nulpf_syslog_frames_rejected_total {}\nulpf_syslog_admitted_total {}\n",
                        counters.udp_received.load(Ordering::Relaxed), counters.udp_dropped.load(Ordering::Relaxed),
                        counters.frame_rejected.load(Ordering::Relaxed), counters.admitted.load(Ordering::Relaxed)) }
                }));
                let socket = tokio::net::TcpListener::bind(setting(
                    "ULPF_COLLECTOR_METRICS",
                    "127.0.0.1:9101",
                ))
                .await?;
                axum::serve(socket, server).await?;
                Ok::<(), anyhow::Error>(())
            };
            tokio::try_join!(ingest::listen(admission), metrics)?;
        }
        Command::Archive => archive::run(State::open().await?).await?,
        Command::Worker => worker::run(State::open().await?).await?,
        Command::Demo { repeat, drift_only } => {
            seed(State::open().await?, repeat, drift_only).await?
        }
        Command::Ingest {
            command:
                IngestCommand::File {
                    file,
                    source,
                    framing,
                },
        } => {
            ensure!(model::valid_name(&source), "invalid source ID");
            let token = std::env::var("ULPF_INGEST_TOKEN").context("set the ingest token")?;
            let server = setting("ULPF_HTTP_URL", "http://127.0.0.1:8080");
            let file = tokio::fs::File::open(file).await?;
            let data = reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(file));
            let response = reqwest::Client::new()
                .post(format!("{server}/api/v1/imports/{source}"))
                .query(&[("framing", framing)])
                .bearer_auth(token)
                .body(data)
                .send()
                .await?
                .error_for_status()?;
            print_json(&response.json::<serde_json::Value>().await?)?;
        }
        Command::Pack {
            command:
                PackCommand::Test {
                    pack,
                    fixture,
                    expect,
                },
        } => {
            let pack = parser::pack_from_yaml(&std::fs::read_to_string(pack)?)?;
            if let Some(fixture) = fixture {
                let frame = Frame::new(
                    Source {
                        id: "fixture".into(),
                        pack: Some(pack.id.clone()),
                        vendor: pack.vendor.clone(),
                        ..Source::default()
                    },
                    "fixture",
                    "whole",
                    std::fs::read(fixture)?,
                );
                let parser =
                    parser::Parser::compile(&parser::Bundle([(pack.id.clone(), pack)].into()))?;
                let id = EventId {
                    stream: Uuid::nil(),
                    partition: 0,
                    offset: 0,
                };
                let result = parser.parse(id, &frame, "fixture", "candidate").event;
                print_json(&result)?;
                ensure!(
                    result.status == expect,
                    "fixture status differs from expectation: {expect}"
                );
            } else {
                print_json(&json!({ "valid":true,"pack":pack.id,"version":pack.version }))?;
            }
        }
        Command::Replay { command } => {
            let state = State::open().await?;
            match command {
                ReplayCommand::Start {
                    candidate,
                    baseline,
                    source,
                    from,
                    until,
                } => {
                    print_json(
                        &replay::create(
                            &state,
                            replay::NewReplay {
                                baseline_release: baseline,
                                candidate_release: candidate,
                                selection: model::Selection {
                                    sources: source,
                                    from,
                                    until,
                                },
                            },
                        )
                        .await?,
                    )?;
                }
                ReplayCommand::Status { id } => {
                    let run = replay::status(&state, id).await?;
                    let comparison = if run.jobs > 0 && run.jobs == run.completed {
                        Some(replay::compare(&state, &run).await?)
                    } else {
                        None
                    };
                    print_json(&json!({ "run":run,"comparison":comparison }))?;
                }
            }
        }
        Command::Evidence {
            command:
                EvidenceCommand::Verify {
                    file,
                    trusted_key,
                    output,
                },
        } => {
            let bundle = serde_json::from_slice(&std::fs::read(file)?)?;
            let raw = evidence::verify(&bundle, trusted_key.as_deref())?;
            if let Some(path) = output {
                let mut output = std::fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(path)?;
                std::io::Write::write_all(&mut output, &raw)?;
            }
            print_json(
                &json!({ "verified":true,"bytes":raw.len(),"sha256":model::sha256(&raw),
                "key_pinned":trusted_key.is_some() }),
            )?;
        }
        Command::Lake {
            command: LakeCommand::Compact { dataset, rows },
        } => {
            print_json(&worker::compact(&State::open().await?, &dataset, rows).await?)?;
        }
    }
    Ok(())
}

fn print_json(value: &impl Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

#[derive(Deserialize)]
struct Fixture {
    source: Source,
    raw: Option<String>,
    base64: Option<String>,
    status: String,
    class_uid: Option<u32>,
    #[serde(default)]
    drift: bool,
}
impl Fixture {
    fn bytes(&self) -> Result<Vec<u8>> {
        match (&self.raw, &self.base64) {
            (Some(raw), None) => Ok(raw.as_bytes().to_vec()),
            (None, Some(encoded)) => Ok(STANDARD.decode(encoded)?),
            _ => anyhow::bail!("fixture must specify exactly one byte representation"),
        }
    }
}

fn fixtures() -> Result<Vec<Fixture>> {
    Ok(serde_json::from_str(include_str!(
        "../fixtures/corpus.json"
    ))?)
}

async fn seed(state: State, repeat: usize, drift_only: bool) -> Result<()> {
    ensure!(
        (1..=1000).contains(&repeat),
        "repeat must be between 1 and 1000"
    );
    let captures = fixtures()?;
    for fixture in &captures {
        if state.source(&fixture.source.id).await?.is_none() {
            state.put_source(&fixture.source).await?;
        }
    }
    let producer = broker::Producer::new(state.stream)?;
    let mut receipts = Vec::new();
    for index in 0..repeat {
        for fixture in &captures {
            if drift_only && !fixture.drift {
                continue;
            }
            let mut frame = Frame::new(fixture.source.clone(), "demo", "whole", fixture.bytes()?);
            frame.received -= chrono::Duration::minutes((repeat - 1 - index).min(29) as i64);
            let id = producer.send(&frame).await?;
            receipts.push(
                json!({"event_id":id.to_string(),"source":fixture.source.id,"sha256":frame.sha256,
                "expected_status":fixture.status,"expected_class_uid":fixture.class_uid}),
            );
        }
    }
    print_json(&json!({ "admitted":receipts.len(), "receipts":receipts }))
}

#[cfg(test)]
mod golden_tests {
    use super::*;
    #[test]
    fn declared_fixture_scope_matches_projection_contract() {
        let parser = parser::Parser::compile(&parser::Bundle::builtin().unwrap()).unwrap();
        for (index, fixture) in fixtures().unwrap().into_iter().enumerate() {
            let position = EventId {
                stream: Uuid::nil(),
                partition: 0,
                offset: index as i64,
            };
            let bytes = fixture.bytes().unwrap();
            let frame = Frame::new(fixture.source, "test", "whole", bytes.clone());
            let result = parser.parse(position, &frame, "golden", "test").event;
            assert_eq!(result.raw_ref.sha256, model::sha256(&bytes));
            assert_eq!(
                result.status, fixture.status,
                "{} {:?}",
                result.source_id, result.diagnostics
            );
            assert_eq!(result.class_uid, fixture.class_uid, "{}", result.source_id);
        }
    }
}
