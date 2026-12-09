use std::{collections::BTreeMap, net::IpAddr, sync::LazyLock};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Datelike, NaiveDateTime, TimeZone, Utc};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    decode::{self, Fields},
    model::{ENGINE, Event, EventId, Frame, RawRef, Trace, VERSION, sha256, valid_name},
};

const SCHEMAS: &str = include_str!("../schemas/ocsf-1.9.0.json");
const FORMATS: &[&str] = &["json", "xml", "csv", "kv", "cef", "leef", "text"];
const BUILTINS: &str = include_str!("../packs/perimeter.yaml");

static VALIDATORS: LazyLock<BTreeMap<String, jsonschema::Validator>> = LazyLock::new(|| {
    let schemas: BTreeMap<String, Value> =
        serde_json::from_str(SCHEMAS).expect("bundled OCSF schema definitions");
    schemas
        .into_iter()
        .map(|(name, schema)| {
            (
                name,
                jsonschema::options()
                    .should_validate_formats(true)
                    .build(&schema)
                    .expect("bundled OCSF schema"),
            )
        })
        .collect()
});
static SCHEMA_FIELDS: LazyLock<BTreeMap<String, Value>> =
    LazyLock::new(|| serde_json::from_str(SCHEMAS).expect("bundled OCSF schema fields"));

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Bundle(pub BTreeMap<String, Pack>);

impl Bundle {
    pub fn builtin() -> Result<Self> {
        let packs: Vec<Pack> = serde_yaml::from_str(BUILTINS)?;
        Ok(Self(
            packs
                .into_iter()
                .map(|pack| (pack.id.clone(), pack))
                .collect(),
        ))
    }
}

pub fn release_digest(bundle: &Bundle) -> Result<String> {
    let document = json!({ "engine": ENGINE, "ocsf": sha256(SCHEMAS.as_bytes()), "packs": bundle });
    Ok(sha256(&serde_json::to_vec(&document)?))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pack {
    pub id: String,
    pub version: String,
    pub vendor: String,
    pub product: String,
    pub decoder: String,
    #[serde(default)]
    pub prefix: Option<String>,
    #[serde(default)]
    pub columns: Vec<String>,
    pub variants: Vec<Variant>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    pub name: String,
    #[serde(default)]
    pub pattern: Option<String>,
    #[serde(default)]
    pub when: BTreeMap<String, String>,
    pub class: String,
    pub activity: u32,
    #[serde(default)]
    pub time: Vec<String>,
    #[serde(default)]
    pub fields: Vec<Rule>,
    #[serde(default)]
    pub constants: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub from: Vec<String>,
    pub to: String,
    #[serde(default = "default_transform")]
    pub transform: String,
    #[serde(default)]
    pub required: bool,
}

fn default_transform() -> String {
    "text".into()
}

struct CompiledPack {
    pack: Pack,
    patterns: Vec<Option<Regex>>,
}

pub struct Parser {
    packs: BTreeMap<String, CompiledPack>,
}

pub struct ParseResult {
    pub event: Event,
    pub extracted: Fields,
}

pub fn pack_from_yaml(yaml: &str) -> Result<Pack> {
    ensure!(yaml.len() <= 128 * 1024, "pack source exceeds 128 KiB");
    let pack: Pack = serde_yaml::from_str(yaml)?;
    compile_pack(&pack)?;
    Ok(pack)
}

fn schema_has_target(class: &str, path: &str) -> bool {
    let mut schema = &SCHEMA_FIELDS[class];
    for key in path.split('.') {
        schema = &schema["properties"][key];
        if schema.is_null() {
            return false;
        }
    }
    !matches!(
        path.split('.').next(),
        Some("class_uid" | "category_uid" | "type_uid" | "activity_id" | "metadata" | "time")
    )
}

fn compile_pack(pack: &Pack) -> Result<CompiledPack> {
    ensure!(valid_name(&pack.id), "invalid pack ID");
    let version: Vec<_> = pack.version.split('.').collect();
    ensure!(
        version.len() == 3
            && version
                .iter()
                .all(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())),
        "pack version must use major.minor.patch"
    );
    ensure!(
        FORMATS.contains(&pack.decoder.as_str()),
        "unsupported decoder"
    );
    ensure!(
        !pack.vendor.is_empty()
            && pack.vendor.len() <= 128
            && !pack.product.is_empty()
            && pack.product.len() <= 128,
        "invalid product metadata"
    );
    ensure!(
        !pack.variants.is_empty() && pack.variants.len() <= 64,
        "pack must have 1 to 64 variants"
    );
    ensure!(
        pack.columns.len() <= 512
            && pack
                .columns
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                == pack.columns.len(),
        "invalid CSV columns"
    );
    let mut patterns = Vec::new();
    for variant in &pack.variants {
        ensure!(
            SCHEMA_FIELDS.contains_key(&variant.class),
            "unknown OCSF class"
        );
        let enum_values = &SCHEMA_FIELDS[&variant.class]["properties"]["activity_id"]["enum"];
        ensure!(
            enum_values
                .as_array()
                .is_some_and(|values| values.contains(&json!(variant.activity))),
            "unknown activity ID for class"
        );
        ensure!(
            valid_name(&variant.name)
                && variant.fields.len() <= 64
                && variant.constants.len() <= 64,
            "invalid variant"
        );
        for field in &variant.fields {
            ensure!(
                !field.from.is_empty() && field.from.len() <= 12,
                "mapping rule needs 1 to 12 input paths"
            );
            ensure!(
                matches!(
                    field.transform.as_str(),
                    "text"
                        | "ip"
                        | "uint"
                        | "port"
                        | "disposition"
                        | "severity"
                        | "syslog_severity"
                        | "cef_severity"
                        | "status"
                        | "http_code"
                ),
                "unsupported field transform"
            );
        }
        for target in variant
            .constants
            .keys()
            .chain(variant.fields.iter().map(|field| &field.to))
        {
            ensure!(
                schema_has_target(&variant.class, target),
                "target {target} is outside the versioned class projection"
            );
        }
        patterns.push(
            variant
                .pattern
                .as_deref()
                .map(|pattern| {
                    ensure!(
                        pattern.starts_with('^') && pattern.len() <= 8192,
                        "variant pattern must be anchored and bounded"
                    );
                    Ok::<_, anyhow::Error>(
                        RegexBuilder::new(pattern).size_limit(256 * 1024).build()?,
                    )
                })
                .transpose()?,
        );
    }
    Ok(CompiledPack {
        pack: pack.clone(),
        patterns,
    })
}

impl Parser {
    pub fn compile(bundle: &Bundle) -> Result<Self> {
        let packs = bundle
            .0
            .iter()
            .map(|(id, pack)| Ok((id.clone(), compile_pack(pack)?)))
            .collect::<Result<_>>()?;
        Ok(Self { packs })
    }

    pub fn parse(&self, id: EventId, frame: &Frame, segment: &str, release: &str) -> ParseResult {
        let mut event = Event {
            envelope_version: 1,
            event_id: id.to_string(),
            source_id: frame.source.id.clone(),
            vendor: frame.source.vendor.clone(),
            received: frame.received,
            event_time: None,
            source_timestamp: None,
            time_basis: "receive_time".into(),
            raw_ref: RawRef {
                segment_id: segment.into(),
                sha256: frame.sha256.clone(),
                bytes: frame.bytes,
            },
            status: "quarantined".into(),
            diagnostics: Vec::new(),
            release_id: release.into(),
            parser: None,
            class_uid: None,
            severity_id: None,
            disposition: None,
            source_ip: None,
            destination_ip: None,
            bytes_total: None,
            ocsf: None,
            lineage: Vec::new(),
        };
        let mut extracted = Fields::new();
        if let Err(code) = self.project(frame, &mut event, &mut extracted) {
            event.diagnostics.push(code.to_string());
        }
        ParseResult { event, extracted }
    }

    fn project(&self, frame: &Frame, event: &mut Event, fields: &mut Fields) -> Result<()> {
        ensure!(frame.framing != "csv-incomplete", "unterminated_csv_record");
        let text =
            std::str::from_utf8(&frame.payload).map_err(|_| anyhow::anyhow!("invalid_encoding"))?;
        let (message, header) = decode::syslog(text.trim_start_matches('\u{feff}'))
            .map_err(|_| anyhow::anyhow!("malformed_syslog"))?;
        *fields = header;
        let Some(pack) = self.select(frame, message)? else {
            // Decode common shapes for authorized inspection even when no profile maps them.
            let format = if message.trim_start().starts_with('{') {
                "json"
            } else if message.trim_start().starts_with('<') {
                "xml"
            } else {
                "text"
            };
            if let Ok(decoded) = decode::structured(format, message, &[]) {
                fields.extend(decoded);
            }
            bail!("unsupported_source");
        };
        event.parser = Some(format!("{}@{}", pack.pack.id, pack.pack.version));
        let decoded = decode::structured(&pack.pack.decoder, message, &pack.pack.columns)
            .map_err(|_| anyhow::anyhow!("malformed_{}", pack.pack.decoder))?;
        fields.extend(decoded);
        let matches: Vec<_> = pack
            .pack
            .variants
            .iter()
            .zip(&pack.patterns)
            .filter_map(|(variant, pattern)| {
                if variant.when.iter().any(|(key, desired)| {
                    !fields
                        .get(key)
                        .and_then(as_text)
                        .is_some_and(|value| value == *desired)
                }) {
                    return None;
                }
                let captures = match pattern {
                    Some(regex) => Some((regex, regex.captures(message)?)),
                    None => None,
                };
                Some((variant, captures))
            })
            .collect();
        let (variant, captures) = match matches.as_slice() {
            [one] => one,
            [] => bail!("unrecognized_variant"),
            _ => bail!("ambiguous_variant"),
        };
        if let Some((regex, captures)) = captures {
            for (index, key) in regex.capture_names().enumerate() {
                if let (Some(key), Some(value)) = (key, captures.get(index)) {
                    fields.insert(key.into(), value.as_str().into());
                }
            }
        }
        event.source_timestamp = variant
            .time
            .iter()
            .chain(std::iter::once(&"_syslog.timestamp".to_string()))
            .find_map(|path| fields.get(path).and_then(as_text));
        if let Some(text) = &event.source_timestamp {
            match parse_time(text, frame.received, &frame.source.timezone) {
                Some((time, basis)) => {
                    event.event_time = Some(time);
                    event.time_basis = basis.into();
                }
                None => event
                    .diagnostics
                    .push("invalid_or_ambiguous_source_time".into()),
            }
        }

        let class = SCHEMA_FIELDS[&variant.class]["properties"]["class_uid"]["const"]
            .as_u64()
            .unwrap() as u32;
        let mut severity = fields
            .get("_syslog.priority")
            .and_then(Value::as_u64)
            .map(|priority| syslog_severity(priority % 8))
            .unwrap_or(0);
        let mut ocsf = json!({
            "activity_id": variant.activity, "category_uid": class / 1000, "class_uid": class,
            "type_uid": class * 100 + variant.activity, "severity_id": severity,
            "time": event.event_time.unwrap_or(event.received).timestamp_millis(),
            "metadata": { "uid": event.event_id, "version": VERSION, "logged_time": event.received.timestamp_millis(),
                "product": {"name": pack.pack.product, "vendor_name": pack.pack.vendor} },
        });
        for (target, value) in &variant.constants {
            assign(&mut ocsf, target, value.clone())?;
        }
        let mut missing_required = false;
        for (index, rule) in variant.fields.iter().enumerate() {
            let input = rule.from.iter().find_map(|path| {
                fields
                    .get(path)
                    .filter(|value| !value.is_null())
                    .map(|value| (path, value))
            });
            let mut state = "missing";
            if let Some((_, value)) = input {
                match convert(value, &rule.transform) {
                    Some(value) => {
                        assign(&mut ocsf, &rule.to, value)?;
                        state = "mapped";
                    }
                    None => {
                        state = "invalid";
                    }
                }
            }
            event.lineage.push(Trace {
                rule: format!("{}/{}", variant.name, index + 1),
                input: input.map_or_else(|| rule.from.join(" | "), |(path, _)| path.clone()),
                target: rule.to.clone(),
                transform: rule.transform.clone(),
                state: state.into(),
            });
            if state == "invalid" || (rule.required && state == "missing") {
                event
                    .diagnostics
                    .push(format!("{}_field:{}", state, rule.to));
            }
            missing_required |= rule.required && state != "mapped";
        }
        if ocsf.get("disposition_id").is_some() {
            ocsf["metadata"]["profiles"] = json!(["security_control"]);
        }
        if missing_required {
            bail!("required_mapping_missing");
        }
        let validator = &VALIDATORS[&variant.class];
        if let Some(error) = validator.iter_errors(&ocsf).next() {
            event
                .diagnostics
                .push(format!("ocsf_schema:{}", error.instance_path));
            bail!("invalid_ocsf_projection");
        }
        event.status = if event.diagnostics.is_empty() {
            "normalized"
        } else {
            "partial"
        }
        .into();
        severity = ocsf["severity_id"].as_u64().unwrap_or(0) as u32;
        event.class_uid = Some(class);
        event.severity_id = Some(severity);
        event.disposition = match ocsf["disposition_id"].as_u64() {
            Some(1) => Some("allowed".into()),
            Some(2) => Some("blocked".into()),
            Some(6) => Some("dropped".into()),
            Some(21) => Some("reset".into()),
            _ => None,
        };
        event.source_ip = ocsf["src_endpoint"]["ip"].as_str().map(str::to_owned);
        event.destination_ip = ocsf["dst_endpoint"]["ip"].as_str().map(str::to_owned);
        event.bytes_total = ocsf["traffic"]["bytes"].as_u64();
        event.ocsf = Some(ocsf);
        Ok(())
    }

    fn select(&self, frame: &Frame, message: &str) -> Result<Option<&CompiledPack>> {
        if let Some(pack) = &frame.source.pack {
            return self
                .packs
                .get(pack)
                .map(Some)
                .context("source_pack_unavailable");
        }
        let candidates: Vec<_> = self
            .packs
            .values()
            .filter(|pack| {
                pack.pack
                    .prefix
                    .as_ref()
                    .is_some_and(|prefix| message.starts_with(prefix))
            })
            .collect();
        match candidates.as_slice() {
            [] => Ok(None),
            [one] => Ok(Some(one)),
            _ => bail!(
                "ambiguous_pack:{}",
                candidates
                    .iter()
                    .map(|pack| pack.pack.id.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        }
    }
}

fn assign(root: &mut Value, path: &str, value: Value) -> Result<()> {
    let (key, rest) = path.split_once('.').unwrap_or((path, ""));
    let object = root
        .as_object_mut()
        .context("conflicting destination field")?;
    if rest.is_empty() {
        object.insert(key.into(), value);
    } else {
        assign(object.entry(key).or_insert_with(|| json!({})), rest, value)?;
    }
    Ok(())
}

fn as_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(value) => Some(value.to_string()),
        _ => None,
    }
}

fn syslog_severity(severity: u64) -> u32 {
    match severity {
        0 => 6,
        1 => 5,
        2 => 5,
        3 => 4,
        4 => 3,
        5 => 2,
        6 | 7 => 1,
        _ => 0,
    }
}

fn convert(value: &Value, kind: &str) -> Option<Value> {
    let text = as_text(value)?;
    let text = text.trim();
    Some(match kind {
        "text" if !text.is_empty() && text.len() <= 4096 => json!(text),
        "ip" => json!(text.parse::<IpAddr>().ok()?.to_string()),
        "uint" => json!(
            text.parse::<u64>()
                .ok()
                .filter(|value| *value <= i64::MAX as u64)?
        ),
        "port" => json!(text.parse::<u16>().ok()?),
        "http_code" => json!(
            text.parse::<u16>()
                .ok()
                .filter(|n| (100..=599).contains(n))?
        ),
        "disposition" => json!(match text.to_ascii_lowercase().as_str() {
            "allow" | "allowed" | "accept" | "pass" | "permit" => 1,
            "deny" | "denied" | "block" | "blocked" => 2,
            "drop" | "dropped" | "drop icmp" => 6,
            "reset" | "reset-both" | "reset-client" | "reset-server" => 21,
            _ => return None,
        }),
        "severity" => json!(match text.to_ascii_lowercase().as_str() {
            "debug" | "info" | "information" | "informational" => 1,
            "notice" | "low" => 2,
            "warn" | "warning" | "medium" => 3,
            "error" | "high" => 4,
            "critical" | "alert" => 5,
            "emergency" | "fatal" => 6,
            _ => return None,
        }),
        "syslog_severity" => json!(syslog_severity(text.parse::<u64>().ok()?)),
        "cef_severity" => json!(match text {
            "0" => 0,
            "1" | "2" | "3" | "Low" => 2,
            "4" | "5" | "6" | "Medium" => 3,
            "7" | "8" | "High" => 4,
            "9" | "10" | "Very-High" => 5,
            _ => return None,
        }),
        "status" => json!(match text.to_ascii_lowercase().as_str() {
            "success" | "ok" | "allow" | "granted" => 1,
            "failure" | "failed" | "denied" | "rejected" => 2,
            _ => return None,
        }),
        _ => return None,
    })
}

fn parse_time(
    text: &str,
    observed: DateTime<Utc>,
    timezone: &str,
) -> Option<(DateTime<Utc>, &'static str)> {
    if let Ok(time) = DateTime::parse_from_rfc3339(text) {
        return Some((time.to_utc(), "source_time"));
    }
    for format in ["%Y-%m-%dT%H:%M:%S%.f%z", "%Y-%m-%d %H:%M:%S%.f%z"] {
        if let Ok(time) = DateTime::parse_from_str(text, format) {
            return Some((time.to_utc(), "source_time"));
        }
    }
    if let Ok(timestamp) = text.parse::<i64>() {
        let value = match text.len() {
            10 => DateTime::from_timestamp(timestamp, 0),
            13 => DateTime::from_timestamp_millis(timestamp),
            16 => DateTime::from_timestamp_micros(timestamp),
            19 => Some(DateTime::from_timestamp_nanos(timestamp)),
            _ => None,
        };
        return value.map(|time| (time, "source_time"));
    }
    let zone: chrono_tz::Tz = timezone.parse().ok()?;
    for format in [
        "%Y/%m/%d %H:%M:%S",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S%.f",
    ] {
        if let Ok(time) = NaiveDateTime::parse_from_str(text, format) {
            return zone
                .from_local_datetime(&time)
                .single()
                .map(|time| (time.to_utc(), "source_timezone"));
        }
    }
    let local = observed.with_timezone(&zone);
    let nearest = [local.year() - 1, local.year(), local.year() + 1]
        .into_iter()
        .filter_map(|year| {
            NaiveDateTime::parse_from_str(&format!("{year} {text}"), "%Y %b %e %H:%M:%S").ok()
        })
        .min_by_key(|candidate| {
            (*candidate - local.naive_local())
                .num_seconds()
                .unsigned_abs()
        })?;
    zone.from_local_datetime(&nearest)
        .single()
        .map(|time| (time.to_utc(), "inferred_year"))
}

pub fn sample_fields(pack: Option<Pack>, text: &str) -> Result<Value> {
    ensure!(text.len() <= 256 * 1024, "sample exceeds 256 KiB");
    let (message, mut fields) = decode::syslog(text)?;
    let format = if message.trim_start().starts_with('{') {
        "json"
    } else if message.starts_with("CEF:") {
        "cef"
    } else if message.starts_with("LEEF:") {
        "leef"
    } else if message.starts_with('<') {
        "xml"
    } else if message.contains('=') {
        "kv"
    } else {
        "text"
    };
    let fields_from_body = if let Some(pack) = pack {
        decode::structured(&pack.decoder, message, &pack.columns)?
    } else {
        decode::structured(format, message, &[])?
    };
    fields.extend(fields_from_body);
    let suggestions: Vec<_> = fields
        .keys()
        .filter_map(|path| {
            let (target, kind) = match path.as_str() {
                "src_ip" | "source.ip" | "src" | "srcip" | "client_ip" | "remote_ip" => {
                    ("src_endpoint.ip", "ip")
                }
                "dst_ip" | "dest_ip" | "dst" | "dstip" | "destination.ip" => {
                    ("dst_endpoint.ip", "ip")
                }
                "action" | "act" => ("disposition_id", "disposition"),
                _ => return None,
            };
            Some(json!({ "from": [path], "to": target, "transform": kind }))
        })
        .collect();
    Ok(json!({ "format": format, "fields": fields, "suggestions": suggestions }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Source;

    #[test]
    fn legacy_year_and_dst_are_stable() {
        let received = "2026-01-01T00:00:30Z".parse().unwrap();
        let (when, basis) = parse_time("Dec 31 23:59:45", received, "UTC").unwrap();
        assert_eq!(when.to_rfc3339(), "2025-12-31T23:59:45+00:00");
        assert_eq!(basis, "inferred_year");
        assert!(parse_time("2025-11-02 01:30:00", received, "America/New_York").is_none());
    }

    #[test]
    fn makes_quarantine_replayable() {
        let mut bundle = Bundle::builtin().unwrap();
        let frame = Frame::new(Source { id: "waf".into(), pack: Some("waf".into()), ..Source::default() },
            "fixtures", "whole", br#"{"remote_ip":"192.0.2.24","destination":{"ip":"198.51.100.6"},"action":"deny","http":{"method":"GET","status":403}}"#.to_vec());
        let id = EventId {
            stream: uuid::Uuid::nil(),
            partition: 4,
            offset: 11,
        };
        let before = Parser::compile(&bundle)
            .unwrap()
            .parse(id, &frame, "test", "old")
            .event;
        assert_eq!(before.status, "quarantined");
        let pack = pack_from_yaml(include_str!("../fixtures/waf-v2.yaml")).unwrap();
        bundle.0.insert(pack.id.clone(), pack);
        let after = Parser::compile(&bundle)
            .unwrap()
            .parse(id, &frame, "test", "new")
            .event;
        assert_eq!(after.status, "normalized", "{:?}", after.diagnostics);
        assert_eq!(after.source_ip.as_deref(), Some("192.0.2.24"));
        assert_eq!(before.event_id, after.event_id);
        assert_eq!(before.raw_ref.sha256, after.raw_ref.sha256);
    }
}
