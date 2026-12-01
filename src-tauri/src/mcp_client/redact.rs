use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use url::Url;

const MASK: &str = "[已隐藏]";

struct Pattern {
    value: String,
    word: bool,
}

#[derive(Default)]
pub(super) struct Credentials {
    patterns: Vec<Pattern>,
}

pub(super) fn credential_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with("key")
        || [
            "token",
            "secret",
            "auth",
            "pass",
            "cookie",
            "credential",
            "session",
            "ticket",
            "signature",
            "csrf",
        ]
        .iter()
        .any(|part| lower.contains(part))
        || matches!(lower.as_str(), "ak" | "sk" | "sig" | "sid" | "pwd")
}

// Query strings and headers also carry ordinary routing and data options. A revision, locale,
// price, or exchange code must never become a global mask in market data.
fn public_field(name: &str, value: &str) -> bool {
    let auth_value = value.split_once(' ').is_some_and(|(scheme, _)| {
        ["bearer", "basic", "token"]
            .iter()
            .any(|s| scheme.eq_ignore_ascii_case(s))
    });
    if credential_name(name) || value.contains("://") || auth_value {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    let field = lower.rsplit(['-', '_']).next().unwrap_or(&lower);
    matches!(
        field,
        "version"
            | "ver"
            | "v"
            | "lang"
            | "language"
            | "locale"
            | "encoding"
            | "market"
            | "exchange"
            | "symbol"
            | "code"
            | "mode"
            | "format"
            | "page"
            | "limit"
            | "offset"
            | "date"
            | "time"
            | "timestamp"
            | "start"
            | "end"
    ) || matches!(value, "true" | "false")
        || (!value.is_empty()
            && value.len() <= 32
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'+' | b'-')))
}

impl Credentials {
    fn add(&mut self, value: &str, sensitive: bool) {
        if !value.is_empty() {
            // An ordinary package/flag value such as "tdx" or "1" can also occur inside
            // tool identifiers and stock codes. Only mask that literal when it is echoed whole.
            let word = (!sensitive || value.len() <= 3) && value.bytes().all(word_byte);
            self.patterns.push(Pattern {
                value: value.to_owned(),
                word,
            });
        }
    }

    pub(super) fn url(&mut self, raw: &str, url: &Url) {
        self.add(raw, true);
        self.add(url.as_str(), true);
        if let Some(query) = url.query() {
            for pair in query.split('&') {
                // Match both wire-encoded and decoded credentials. A bare query may itself be a key.
                let Some((key, value)) = url::form_urlencoded::parse(pair.as_bytes()).next() else {
                    continue;
                };
                if let Some((_, encoded)) = pair.split_once('=') {
                    if !public_field(&key, &value) {
                        self.add(encoded, true);
                        self.add(&value, true);
                    }
                } else {
                    self.add(pair, true);
                    self.add(&key, true);
                }
            }
        }
        let mut after_credential_name = false;
        for segment in url.path().split('/').filter(|s| !super::public_route(s)) {
            self.add(segment, after_credential_name);
            let decoded = percent_encoding::percent_decode_str(segment).decode_utf8_lossy();
            self.add(&decoded, after_credential_name);
            after_credential_name = credential_name(&decoded);
        }
        if let Some(password) = url.password() {
            self.add(password, true);
            self.add(
                &percent_encoding::percent_decode_str(password).decode_utf8_lossy(),
                true,
            );
        }
    }

    pub(super) fn parameter(&mut self, value: &str, sensitive: bool) {
        self.add(value, sensitive);
        if let Some((scheme, token)) = value.split_once(' ')
            && ["bearer", "basic", "token"]
                .iter()
                .any(|s| scheme.eq_ignore_ascii_case(s))
        {
            self.add(token.trim(), true);
            if scheme.eq_ignore_ascii_case("basic")
                && let Ok(bytes) = STANDARD.decode(token.trim())
                && let Ok(pair) = std::str::from_utf8(&bytes)
                && let Some((_, password)) = pair.split_once(':')
            {
                self.add(pair, true);
                self.add(password, true);
            }
        }
        if value.contains("://")
            && let Ok(url) = Url::parse(value)
            && matches!(url.scheme(), "http" | "https")
        {
            self.url(value, &url);
        }
    }

    pub(super) fn header(&mut self, name: &str, value: &str) {
        if public_field(name, value) {
            return;
        }
        self.parameter(value, true);
        if name == "cookie" {
            for cookie in value.split(';') {
                if let Some((_, v)) = cookie.trim().split_once('=') {
                    self.add(v.trim_matches('"'), true);
                }
            }
        }
    }

    pub(super) fn prepare(&mut self) {
        self.patterns.sort_by(|a, b| {
            b.value
                .len()
                .cmp(&a.value.len())
                .then_with(|| a.value.cmp(&b.value))
                .then_with(|| a.word.cmp(&b.word))
        });
        self.patterns.dedup_by(|a, b| a.value == b.value);
    }

    pub(super) fn text(&self, text: &mut String) -> bool {
        let mut changed = false;
        for p in &self.patterns {
            let mut masked = String::new();
            let mut start = 0;
            for (pos, found) in text.match_indices(&p.value) {
                let end = pos + found.len();
                if p.word
                    && (text[..pos].bytes().next_back().is_some_and(word_byte)
                        || text[end..].bytes().next().is_some_and(word_byte))
                {
                    continue;
                }
                masked.push_str(&text[start..pos]);
                masked.push_str(MASK);
                start = end;
            }
            if start > 0 {
                masked.push_str(&text[start..]);
                *text = masked;
                changed = true;
            }
        }
        changed
    }

    pub(super) fn redact(&self, value: &mut Value) -> bool {
        if self.patterns.is_empty() {
            return false;
        }
        match value {
            Value::String(t) => {
                if self.patterns.iter().any(|p| p.value == *t) {
                    *t = MASK.to_owned();
                    return true;
                }
                // MCP commonly wraps rows in a text content block. Mask JSON strings and keys
                // using the same rules as structuredContent, leaving numeric/date fields usable.
                if t.trim_start().starts_with(['{', '['])
                    && let Ok(mut document) = serde_json::from_str::<Value>(t)
                {
                    if self.redact(&mut document) {
                        *t = document.to_string();
                        return true;
                    }
                    return false;
                }
                self.text(t)
            }
            Value::Array(a) => {
                let mut changed = false;
                for v in a {
                    changed |= self.redact(v);
                }
                changed
            }
            Value::Object(o) => {
                let mut changed = false;
                let keys: Vec<_> = o
                    .keys()
                    .filter(|k| self.patterns.iter().any(|p| k.contains(&p.value)))
                    .cloned()
                    .collect();
                for mut key in keys {
                    if let Some(v) = o.remove(&key) {
                        changed |= self.text(&mut key);
                        o.entry(key).or_insert(v);
                    }
                }
                for v in o.values_mut() {
                    changed |= self.redact(v);
                }
                changed
            }
            _ => false,
        }
    }
}

fn word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}
