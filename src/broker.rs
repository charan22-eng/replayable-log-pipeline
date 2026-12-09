use std::time::Duration;

use anyhow::{Context, Result};
use rdkafka::{
    ClientConfig,
    admin::{AdminClient, AdminOptions, NewTopic, TopicReplication},
    client::DefaultClientContext,
    error::RDKafkaErrorCode,
    producer::{FutureProducer, FutureRecord},
};
use uuid::Uuid;

use crate::{
    model::{EventId, Frame},
    setting,
};

pub const TOPIC: &str = "ulpf-raw-v1";

pub fn config() -> ClientConfig {
    let mut client = ClientConfig::new();
    client.set(
        "bootstrap.servers",
        setting("ULPF_KAFKA_BROKERS", "localhost:9092"),
    );
    for (env, key) in [
        ("ULPF_KAFKA_SECURITY_PROTOCOL", "security.protocol"),
        ("ULPF_KAFKA_SSL_CA", "ssl.ca.location"),
        ("ULPF_KAFKA_SASL_MECHANISM", "sasl.mechanism"),
        ("ULPF_KAFKA_SASL_USERNAME", "sasl.username"),
        ("ULPF_KAFKA_SASL_PASSWORD", "sasl.password"),
    ] {
        if let Ok(value) = std::env::var(env) {
            client.set(key, value);
        }
    }
    client
}

pub async fn ensure_topic() -> Result<()> {
    let partitions = setting("ULPF_KAFKA_PARTITIONS", "12").parse()?;
    let replicas = setting("ULPF_KAFKA_REPLICAS", "1").parse()?;
    let min_isr = setting("ULPF_KAFKA_MIN_ISR", "1");
    let client: AdminClient<DefaultClientContext> = config().create()?;
    let topics = [
        NewTopic::new(TOPIC, partitions, TopicReplication::Fixed(replicas))
            .set("cleanup.policy", "delete")
            .set("retention.ms", "-1")
            .set("retention.bytes", "-1")
            .set("min.insync.replicas", &min_isr),
    ];
    let result = client
        .create_topics(
            &topics,
            &AdminOptions::new().request_timeout(Some(Duration::from_secs(15))),
        )
        .await?;
    for item in result {
        if let Err((name, error)) = item {
            if error != RDKafkaErrorCode::TopicAlreadyExists {
                anyhow::bail!("cannot provision {name}: {error}");
            }
        }
    }
    Ok(())
}

#[derive(Clone)]
pub struct Producer {
    inner: FutureProducer,
    stream: Uuid,
}

impl Producer {
    pub fn new(stream: Uuid) -> Result<Self> {
        let inner = config()
            .set("enable.idempotence", "true")
            .set("acks", "all")
            .set("linger.ms", "5")
            .set("compression.type", "zstd")
            .set("message.timeout.ms", "12000")
            .create()?;
        Ok(Self { inner, stream })
    }

    pub async fn send(&self, frame: &Frame) -> Result<EventId> {
        let body = rmp_serde::to_vec_named(frame).context("encoding capture")?;
        let delivery = self
            .inner
            .send(
                FutureRecord::to(TOPIC).key(&frame.source.id).payload(&body),
                Duration::from_secs(2),
            )
            .await
            .map_err(|(error, _message)| error)?;
        Ok(EventId {
            stream: self.stream,
            partition: delivery.partition,
            offset: delivery.offset,
        })
    }
}
