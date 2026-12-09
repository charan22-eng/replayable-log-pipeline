use std::{net::IpAddr, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Utc};
use reqwest::{Method, RequestBuilder, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    db::State,
    model::{Event, valid_name},
};

#[derive(Clone)]
pub struct Search {
    client: reqwest::Client,
    url: String,
    auth: Option<(String, String)>,
}

#[derive(Deserialize, Default)]
pub struct EventQuery {
    pub dataset: Option<String>,
    pub source: Option<String>,
    pub status: Option<String>,
    pub disposition: Option<String>,
    pub ip: Option<IpAddr>,
    pub class_uid: Option<u32>,
    pub from: Option<DateTime<Utc>>,
    pub until: Option<DateTime<Utc>>,
    pub cursor: Option<String>,
    pub size: Option<u16>,
}

impl Search {
    pub fn new(state: &State) -> Self {
        let auth = std::env::var("ULPF_OPENSEARCH_USER")
            .ok()
            .zip(std::env::var("ULPF_OPENSEARCH_PASSWORD").ok());
        Self {
            client: state.http.clone(),
            url: crate::setting("ULPF_OPENSEARCH_URL", "http://localhost:9200")
                .trim_end_matches('/')
                .into(),
            auth,
        }
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let request = self.client.request(method, format!("{}{path}", self.url));
        match &self.auth {
            Some((user, password)) => request.basic_auth(user, Some(password)),
            None => request,
        }
    }

    pub async fn ensure_index(&self, dataset: &str) -> Result<()> {
        ensure!(valid_name(dataset), "invalid search dataset");
        let index = format!("/ulpf-{dataset}");
        let head = self.request(Method::HEAD, &index).send().await?.status();
        if head.is_success() {
            return Ok(());
        }
        ensure!(
            head == StatusCode::NOT_FOUND,
            "search index check failed ({head})"
        );
        let replicas: u32 = crate::setting("ULPF_SEARCH_REPLICAS", "0").parse()?;
        let shards: u32 = crate::setting("ULPF_SEARCH_SHARDS", "1").parse()?;
        let response = self.request(Method::PUT, &index).json(&json!({
            "settings": {"number_of_shards": shards, "number_of_replicas": replicas, "refresh_interval": "1s"},
            "mappings": {"dynamic": false, "properties": {
                "event_id": {"type":"keyword"}, "source_id": {"type":"keyword"}, "vendor": {"type":"keyword"},
                "status": {"type":"keyword"}, "diagnostics": {"type":"keyword"}, "received": {"type":"date"},
                "event_time": {"type":"date"}, "class_uid": {"type":"integer"}, "disposition": {"type":"keyword"},
                "source_ip": {"type":"ip"}, "destination_ip": {"type":"ip"}, "severity_id": {"type":"integer"},
                "bytes_total": {"type":"long"}, "release_id": {"type":"keyword"}
            }}
        })).send().await?;
        let status = response.status();
        if !status.is_success() {
            let body: Value = response.json().await?;
            ensure!(
                body["error"]["type"] == "resource_already_exists_exception",
                "search index creation failed ({status})"
            );
        }
        Ok(())
    }

    pub async fn index(&self, dataset: &str, events: &[Event]) -> Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        self.ensure_index(dataset).await?;
        for batch in events.chunks(384) {
            let mut pending: Vec<_> = batch.iter().collect();
            for attempt in 0..4 {
                let mut body = Vec::new();
                for event in &pending {
                    serde_json::to_writer(&mut body, &json!({"index": {"_id": event.event_id}}))?;
                    body.push(b'\n');
                    serde_json::to_writer(&mut body, event)?;
                    body.push(b'\n');
                }
                let response = self
                    .request(Method::POST, &format!("/ulpf-{dataset}/_bulk"))
                    .header("content-type", "application/x-ndjson")
                    .body(body)
                    .send()
                    .await?;
                let status = response.status();
                if status.is_success() {
                    let body: Value = response.json().await?;
                    let items = body["items"]
                        .as_array()
                        .context("missing bulk response items")?;
                    ensure!(items.len() == pending.len(), "bulk response count mismatch");
                    let mut retry = Vec::new();
                    for (item, event) in items.iter().zip(&pending) {
                        let code = item["index"]["status"]
                            .as_u64()
                            .context("missing index status")?;
                        if (200..300).contains(&code) {
                            continue;
                        }
                        if matches!(code, 429 | 500 | 502 | 503 | 504) {
                            retry.push(*event);
                        } else {
                            bail!("search rejected event {} ({code})", event.event_id);
                        }
                    }
                    pending = retry;
                    if pending.is_empty() {
                        break;
                    }
                } else {
                    ensure!(
                        matches!(status.as_u16(), 429 | 500 | 502 | 503 | 504),
                        "search bulk request failed ({status})"
                    );
                }
                if attempt < 3 {
                    tokio::time::sleep(Duration::from_millis(100 * 2_u64.pow(attempt))).await;
                }
            }
            ensure!(pending.is_empty(), "search bulk retries exhausted");
        }
        Ok(())
    }

    pub async fn refresh(&self, dataset: &str) -> Result<()> {
        self.ensure_index(dataset).await?;
        self.request(Method::POST, &format!("/ulpf-{dataset}/_refresh"))
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    pub async fn event(&self, dataset: &str, id: &str) -> Result<Option<Value>> {
        let response = self
            .request(Method::GET, &format!("/ulpf-{dataset}/_doc/{id}"))
            .send()
            .await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let item: Value = response.error_for_status()?.json().await?;
        Ok(item.get("_source").cloned())
    }

    pub async fn events(&self, dataset: &str, filters: EventQuery) -> Result<Value> {
        let mut expressions = Vec::new();
        for (field, value) in [
            ("source_id", filters.source),
            ("status", filters.status),
            ("disposition", filters.disposition),
        ] {
            if let Some(value) = value {
                expressions.push(json!({ "term": { field: value } }));
            }
        }
        if let Some(class) = filters.class_uid {
            expressions.push(json!({ "term": { "class_uid": class } }));
        }
        if let Some(ip) = filters.ip {
            expressions.push(json!({"bool":{"should":[{"term":{"source_ip":ip}},{"term":{"destination_ip":ip}}], "minimum_should_match":1}}));
        }
        if let Some(from) = filters.from {
            expressions.push(json!({"range":{"received":{"gte":from}}}));
        }
        if let Some(until) = filters.until {
            expressions.push(json!({"range":{"received":{"lt":until}}}));
        }
        let size = filters.size.unwrap_or(50).clamp(1, 200);
        let mut query = json!({ "size": size + 1, "track_total_hits": true,
            "sort": [{"received":"desc"},{"event_id":"desc"}],
            "query": {"bool":{"filter":expressions}} });
        if let Some(cursor) = filters.cursor {
            ensure!(cursor.len() <= 512, "invalid cursor");
            let parsed: Vec<Value> = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(cursor)?)?;
            ensure!(
                parsed.len() == 2 && parsed[0].is_i64() && parsed[1].is_string(),
                "invalid cursor"
            );
            query["search_after"] = json!(parsed);
        }
        let response = self.query(dataset, &query).await?;
        let hits = response["hits"]["hits"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let page: Vec<_> = hits
            .iter()
            .take(size as usize)
            .map(|hit| &hit["_source"])
            .collect();
        let next = if hits.len() > size as usize {
            Some(URL_SAFE_NO_PAD.encode(serde_json::to_vec(&hits[size as usize - 1]["sort"])?))
        } else {
            None
        };
        Ok(
            json!({ "events": page, "total": response["hits"]["total"]["value"].as_u64().unwrap_or(0), "cursor": next }),
        )
    }

    async fn query(&self, dataset: &str, request: &Value) -> Result<Value> {
        let response = self
            .request(Method::POST, &format!("/ulpf-{dataset}/_search"))
            .json(request)
            .send()
            .await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(json!({}));
        }
        Ok(response.error_for_status()?.json().await?)
    }

    pub async fn overview(&self, dataset: &str) -> Result<Value> {
        let result = self.query(dataset, &json!({
            "size":0, "track_total_hits":true,
            "aggs": {
                "statuses":{"terms":{"field":"status","size":3}},
                "timeline":{"date_histogram":{"field":"received","fixed_interval":"1m","min_doc_count":1},"aggs":{"quarantine":{"filter":{"term":{"status":"quarantined"}}}}},
                "sources":{"terms":{"field":"source_id","size":100},"aggs":{
                    "bad":{"filter":{"term":{"status":"quarantined"}}},
                    "missing":{"filter":{"prefix":{"diagnostics":"missing_field:"}}},
                    "recent":{"filter":{"range":{"received":{"gte":"now-15m"}}},"aggs":{
                       "bad":{"filter":{"term":{"status":"quarantined"}}},
                       "missing":{"filter":{"prefix":{"diagnostics":"missing_field:"}}}
                    }},
                    "prior":{"filter":{"range":{"received":{"gte":"now-30m","lt":"now-15m"}}},"aggs":{
                       "bad":{"filter":{"term":{"status":"quarantined"}}},
                       "missing":{"filter":{"prefix":{"diagnostics":"missing_field:"}}}
                    }}
                }},
                "reasons":{"terms":{"field":"diagnostics","size":8}}
            }
        })).await?;
        Ok(
            json!({ "total": result["hits"]["total"]["value"].as_u64().unwrap_or(0), "aggregations": result["aggregations"] }),
        )
    }
}
