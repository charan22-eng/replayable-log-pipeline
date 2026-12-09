use std::{collections::BTreeMap, fmt};

use anyhow::{Context, Result, bail, ensure};
use quick_xml::{Reader, events::Event as Xml};
use regex::Regex;
use serde::{
    Deserialize, Deserializer,
    de::{self, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Value};
use std::sync::LazyLock;

pub type Fields = BTreeMap<String, Value>;

static LEGACY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"^<(?P<pri>[0-9]{1,3})>(?P<time>[A-Z][a-z]{2} +[0-9]{1,2} [0-9]{2}:[0-9]{2}:[0-9]{2}) (?P<host>\S+) (?P<message>[\s\S]*)$"
).unwrap()
});

pub fn syslog(message: &str) -> Result<(&str, Fields)> {
    let mut fields = Fields::new();
    let Some((priority, body)) = message.strip_prefix('<').and_then(|m| m.split_once('>')) else {
        return Ok((message, fields));
    };
    if priority.is_empty() || !priority.bytes().all(|byte| byte.is_ascii_digit()) {
        return Ok((message, fields));
    }
    let priority = priority.parse::<u8>().context("invalid_syslog_priority")?;
    ensure!(priority <= 191, "invalid_syslog_priority");
    fields.insert("_syslog.priority".into(), priority.into());
    if let Some(captures) = LEGACY.captures(message) {
        fields.insert("_syslog.timestamp".into(), captures["time"].into());
        fields.insert("_syslog.host".into(), captures["host"].into());
        let remainder = captures.name("message").unwrap().as_str();
        // A vendor payload may start directly after HOSTNAME.
        if let Some((tag, content)) = remainder.split_once(": ") {
            if !tag.starts_with('%') && tag.len() <= 48 && !tag.contains(' ') {
                fields.insert("_syslog.app".into(), tag.into());
                return Ok((content, fields));
            }
        }
        return Ok((remainder, fields));
    }
    let mut header = body.splitn(7, ' ');
    let version = header.next().unwrap_or_default();
    if version.bytes().all(|b| b.is_ascii_digit()) && !version.is_empty() {
        ensure!(version == "1", "unsupported_syslog_version");
        for key in ["timestamp", "host", "app", "procid", "msgid"] {
            let value = header
                .next()
                .filter(|part| !part.is_empty())
                .context("incomplete_syslog_header")?;
            if value != "-" {
                fields.insert(format!("_syslog.{key}"), value.into());
            }
        }
        let rest = header.next().context("missing_syslog_structured_data")?;
        let end = if rest.starts_with('-') {
            1
        } else {
            ensure!(rest.starts_with('['), "invalid_syslog_structured_data");
            let mut offset = 0;
            let mut escaped = false;
            let mut quoted = false;
            for (i, ch) in rest.char_indices() {
                if escaped {
                    escaped = false;
                    continue;
                }
                match ch {
                    '\\' if quoted => escaped = true,
                    '"' => quoted = !quoted,
                    ']' if !quoted => {
                        offset = i + 1;
                        if rest.as_bytes().get(offset) != Some(&b'[') {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            ensure!(!quoted && offset > 0, "incomplete_syslog_structured_data");
            offset
        };
        if end > 1 {
            fields.insert("_syslog.structured_data".into(), rest[..end].into());
        }
        let message = &rest[end..];
        ensure!(
            message.is_empty() || message.starts_with(' '),
            "invalid_syslog_message_separator"
        );
        return Ok((message.strip_prefix(' ').unwrap_or(message), fields));
    }
    // Legacy devices also emit a bare PRI prefix.
    Ok((body, fields))
}

struct UniqueJson(Value);
impl<'de> Deserialize<'de> for UniqueJson {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        struct Node;
        impl<'de> Visitor<'de> for Node {
            type Value = UniqueJson;
            fn expecting(&self, out: &mut fmt::Formatter) -> fmt::Result {
                out.write_str("a JSON value")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(UniqueJson(Value::Null))
            }
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                self.visit_unit()
            }
            fn visit_bool<E: de::Error>(self, value: bool) -> Result<Self::Value, E> {
                Ok(UniqueJson(value.into()))
            }
            fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
                Ok(UniqueJson(value.into()))
            }
            fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
                Ok(UniqueJson(value.into()))
            }
            fn visit_f64<E: de::Error>(self, value: f64) -> Result<Self::Value, E> {
                Ok(UniqueJson(value.into()))
            }
            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(UniqueJson(value.into()))
            }
            fn visit_string<E: de::Error>(self, value: String) -> Result<Self::Value, E> {
                Ok(UniqueJson(value.into()))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut object = Map::new();
                while let Some((key, UniqueJson(value))) = map.next_entry::<String, UniqueJson>()? {
                    if object.insert(key, value).is_some() {
                        return Err(de::Error::custom("duplicate JSON key"));
                    }
                    if object.len() > 512 {
                        return Err(de::Error::custom("too many JSON keys"));
                    }
                }
                Ok(UniqueJson(Value::Object(object)))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut items = Vec::new();
                while let Some(UniqueJson(value)) = seq.next_element()? {
                    if items.len() >= 512 {
                        return Err(de::Error::custom("too many JSON items"));
                    }
                    items.push(value);
                }
                Ok(UniqueJson(Value::Array(items)))
            }
        }
        de.deserialize_any(Node)
    }
}

fn flatten(value: Value, path: &str, fields: &mut Fields, depth: usize) -> Result<()> {
    ensure!(
        depth <= 32 && fields.len() <= 512,
        "structured data exceeds limits"
    );
    match value {
        Value::Object(object) => {
            for (key, value) in object {
                let escaped = key.replace('~', "~0").replace('.', "~1");
                let path = if path.is_empty() {
                    escaped
                } else {
                    format!("{path}.{escaped}")
                };
                flatten(value, &path, fields, depth + 1)?;
            }
        }
        Value::Array(items) => {
            for (index, value) in items.into_iter().enumerate() {
                flatten(value, &format!("{path}.{index}"), fields, depth + 1)?;
            }
        }
        other => {
            fields.insert(path.to_owned(), other);
        }
    }
    Ok(())
}

pub fn structured(format: &str, text: &str, columns: &[String]) -> Result<Fields> {
    let text = text.trim_start_matches('\u{feff}');
    match format {
        "json" => {
            let UniqueJson(value) = serde_json::from_str(text)?;
            ensure!(value.is_object(), "expected a JSON object");
            let mut fields = Fields::new();
            flatten(value, "", &mut fields, 0)?;
            Ok(fields)
        }
        "xml" => xml(text),
        "csv" => {
            let mut reader = csv::ReaderBuilder::new()
                .has_headers(false)
                .from_reader(text.as_bytes());
            let records = reader.records().collect::<Result<Vec<_>, _>>()?;
            ensure!(records.len() == 1, "expected one CSV record");
            let record = &records[0];
            ensure!(record.len() <= 512, "too many CSV columns");
            if !columns.is_empty() {
                ensure!(
                    record.len() == columns.len(),
                    "CSV layout does not match its profile"
                );
            }
            Ok(record
                .iter()
                .enumerate()
                .map(|(i, value)| {
                    (
                        columns.get(i).cloned().unwrap_or_else(|| i.to_string()),
                        Value::from(value),
                    )
                })
                .collect())
        }
        "kv" => kv(text),
        "cef" => cef(text),
        "leef" => leef(text),
        "text" => Ok(Fields::new()),
        _ => bail!("unsupported decoder"),
    }
}

fn insert(fields: &mut Fields, key: String, value: String) -> Result<()> {
    ensure!(fields.len() < 512, "too many fields");
    ensure!(
        fields.insert(key, value.into()).is_none(),
        "duplicate field"
    );
    Ok(())
}

fn xml(text: &str) -> Result<Fields> {
    let mut reader = Reader::from_str(text);
    let mut fields = Fields::new();
    let mut ancestry = Vec::<String>::new();
    let mut root_seen = false;
    loop {
        match reader.read_event()? {
            Xml::Start(tag) | Xml::Empty(tag) => {
                let empty =
                    text.as_bytes().get(reader.buffer_position() as usize - 2) == Some(&b'/');
                if ancestry.is_empty() {
                    ensure!(!root_seen, "expected one XML document");
                    root_seen = true;
                }
                ensure!(ancestry.len() < 32, "XML depth exceeds 32");
                let name = std::str::from_utf8(tag.name().as_ref())?.to_owned();
                ancestry.push(name);
                for attr in tag.attributes() {
                    let attr = attr?;
                    let key = std::str::from_utf8(attr.key.as_ref())?;
                    insert(
                        &mut fields,
                        format!("{}.@{key}", ancestry.join(".")),
                        attr.unescape_value()?.into_owned(),
                    )?;
                }
                if empty {
                    ancestry.pop();
                }
            }
            Xml::End(_) => {
                ancestry.pop().context("unexpected XML closing tag")?;
            }
            Xml::Text(value) => {
                let decoded = value.xml_content()?;
                if !decoded.trim().is_empty() {
                    ensure!(!ancestry.is_empty(), "text outside XML document");
                    let key = ancestry.join(".");
                    if let Some(Value::String(previous)) = fields.get_mut(&key) {
                        previous.push_str(&decoded);
                    } else {
                        insert(&mut fields, key, decoded.into_owned())?;
                    }
                }
            }
            Xml::CData(value) => {
                ensure!(!ancestry.is_empty(), "CDATA outside XML document");
                let key = ancestry.join(".");
                let decoded = value.decode()?;
                if let Some(Value::String(previous)) = fields.get_mut(&key) {
                    previous.push_str(&decoded);
                } else {
                    insert(&mut fields, key, decoded.into_owned())?;
                }
            }
            Xml::GeneralRef(value) => {
                ensure!(!ancestry.is_empty(), "reference outside XML document");
                let name = value.decode()?;
                let unescaped = quick_xml::escape::unescape(&format!("&{name};"))?.into_owned();
                let key = ancestry.join(".");
                if let Some(Value::String(previous)) = fields.get_mut(&key) {
                    previous.push_str(&unescaped);
                } else {
                    insert(&mut fields, key, unescaped)?;
                }
            }
            Xml::DocType(_) => bail!("XML document type declarations are disabled"),
            Xml::Eof => break,
            _ => {}
        }
    }
    ensure!(root_seen && ancestry.is_empty(), "incomplete XML document");
    Ok(fields)
}

fn kv(mut input: &str) -> Result<Fields> {
    let mut result = Fields::new();
    while !input.trim_start().is_empty() {
        input = input.trim_start();
        let (key, rest) = input
            .split_once('=')
            .context("missing key=value separator")?;
        ensure!(
            !key.is_empty() && !key.chars().any(char::is_whitespace),
            "invalid key"
        );
        let (value, tail) = if let Some(quoted) = rest.strip_prefix('"') {
            let mut value = String::new();
            let mut escaped = false;
            let mut end = None;
            for (i, ch) in quoted.char_indices() {
                if escaped {
                    value.push(ch);
                    escaped = false;
                    continue;
                }
                if ch == '\\' {
                    escaped = true;
                    continue;
                }
                if ch == '"' {
                    end = Some(i + 1);
                    break;
                }
                value.push(ch);
            }
            let end = end.context("unterminated quoted value")?;
            (value, &quoted[end..])
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            (rest[..end].to_owned(), &rest[end..])
        };
        insert(&mut result, key.to_owned(), value)?;
        input = tail;
    }
    Ok(result)
}

fn cef_column(input: &str) -> Result<(String, &str)> {
    let mut field = String::new();
    let mut escaped = false;
    for (i, ch) in input.char_indices() {
        if escaped {
            ensure!(matches!(ch, '\\' | '|'), "invalid CEF header escape");
            field.push(ch);
            escaped = false;
        } else if ch == '|' {
            return Ok((field, &input[i + 1..]));
        } else if ch == '\\' {
            escaped = true;
        } else {
            field.push(ch);
        }
    }
    bail!("incomplete CEF header")
}

static CEF_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^| )([a-zA-Z0-9_]+)=").unwrap());

fn cef(input: &str) -> Result<Fields> {
    let mut rest = input.strip_prefix("CEF:").context("missing CEF header")?;
    let mut fields = Fields::new();
    for key in [
        "version",
        "vendor",
        "product",
        "product_version",
        "event_code",
        "name",
        "severity",
    ] {
        let (value, tail) = cef_column(rest)?;
        insert(&mut fields, format!("_cef.{key}"), value)?;
        rest = tail;
    }
    let keys: Vec<_> = CEF_KEY
        .captures_iter(rest)
        .filter(|each| {
            let found = each.get(0).unwrap();
            found.start() == 0
                || rest[..found.start()]
                    .chars()
                    .rev()
                    .take_while(|&c| c == '\\')
                    .count()
                    % 2
                    == 0
        })
        .collect();
    ensure!(
        rest.is_empty()
            || keys
                .first()
                .is_some_and(|key| key.get(0).unwrap().start() == 0),
        "invalid CEF extension"
    );
    for (index, key) in keys.iter().enumerate() {
        let begin = key.get(0).unwrap().end();
        let end = keys
            .get(index + 1)
            .map_or(rest.len(), |next| next.get(0).unwrap().start());
        let mut value = String::new();
        let mut chars = rest[begin..end].chars();
        while let Some(ch) = chars.next() {
            value.push(if ch == '\\' {
                match chars.next() {
                    Some('n') => '\n',
                    Some('r') => '\r',
                    Some('=') => '=',
                    Some('\\') => '\\',
                    _ => bail!("invalid CEF extension escape"),
                }
            } else {
                ch
            });
        }
        insert(&mut fields, key[1].to_owned(), value)?;
    }
    Ok(fields)
}

fn leef(input: &str) -> Result<Fields> {
    let mut rest = input.strip_prefix("LEEF:").context("missing LEEF header")?;
    let mut fields = Fields::new();
    for key in [
        "version",
        "vendor",
        "product",
        "product_version",
        "event_code",
    ] {
        let (value, tail) = rest.split_once('|').context("incomplete LEEF header")?;
        insert(&mut fields, format!("_leef.{key}"), value.to_owned())?;
        rest = tail;
    }
    let separator = match fields.get("_leef.version").and_then(Value::as_str) {
        Some("1.0") => '\t',
        Some("2.0") => {
            let (delimiter, tail) = rest.split_once('|').context("missing LEEF 2 delimiter")?;
            rest = tail;
            if let Some(code) = delimiter
                .strip_prefix("0x")
                .or_else(|| delimiter.strip_prefix('x'))
            {
                char::from_u32(u32::from_str_radix(code, 16)?).context("invalid LEEF delimiter")?
            } else {
                let mut chars = delimiter.chars();
                let separator = chars.next().context("empty LEEF delimiter")?;
                ensure!(chars.next().is_none(), "invalid LEEF delimiter");
                separator
            }
        }
        _ => bail!("unsupported LEEF version"),
    };
    for part in rest.split(separator).filter(|part| !part.is_empty()) {
        let (key, value) = part.split_once('=').context("invalid LEEF attribute")?;
        insert(&mut fields, key.to_owned(), value.to_owned())?;
    }
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_wrapped_structured_data_and_no_timestamp() {
        let (message, fields) =
            syslog(r#"<34>1 - relay app 11 id [vendor@1 key="a\]b"][trace@1 id="3"] {"a":1}"#)
                .unwrap();
        assert_eq!(message, r#"{"a":1}"#);
        assert_eq!(fields["_syslog.host"], "relay");
        assert!(!fields.contains_key("_syslog.timestamp"));
    }

    #[test]
    fn preserves_decoder_semantics() {
        let fields = structured(
            "cef",
            r"CEF:0|Demo|Edge|1|42|log\|event|5|msg=a\=b\na src=192.0.2.5",
            &[],
        )
        .unwrap();
        assert_eq!(fields["msg"], "a=b\na");
        assert_eq!(fields["_cef.name"], "log|event");
        assert_eq!(
            structured("leef", "LEEF:2.0|A|B|1|ok|x5E|src=192.0.2.4^act=allow", &[]).unwrap()["act"],
            "allow"
        );
        assert_eq!(
            structured("xml", "<event><note>A&amp;B</note></event>", &[]).unwrap()["event.note"],
            "A&B"
        );
        assert!(structured("xml", "<!DOCTYPE event><event/>", &[]).is_err());
        assert!(structured("json", r#"{"a":1,"a":2}"#, &[]).is_err());
        assert_eq!(
            structured("csv", "\"x,y\",\"a\nb\"", &[]).unwrap()["1"],
            "a\nb"
        );
    }
}
