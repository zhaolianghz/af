use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub const DEFAULT_JEV_BASE_URL: &str = "https://api.typesafe.ai";
pub const DEFAULT_JEV_MODEL: &str = "jev-latest";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct JevConfig {
    pub enabled: bool,
    pub base_url: String,
    pub model: String,
    pub confidence_threshold: f64,
    pub use_in_watcher: bool,
    pub use_in_routing: bool,
    pub use_in_planner_review: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_key_configured: Option<bool>,
}

impl Default for JevConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: DEFAULT_JEV_BASE_URL.to_string(),
            model: std::env::var("JEV_MODEL").unwrap_or_else(|_| DEFAULT_JEV_MODEL.to_string()),
            confidence_threshold: 0.75,
            use_in_watcher: true,
            use_in_routing: true,
            use_in_planner_review: true,
            has_key_configured: None,
        }
    }
}

impl JevConfig {
    pub fn clamped_threshold(&self) -> f64 {
        if self.confidence_threshold.is_finite() {
            self.confidence_threshold.clamp(0.0, 1.0)
        } else {
            0.75
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum JevQuestion {
    Choice {
        instructions: String,
        criteria: Value,
    },
    Noul {
        instructions: String,
    },
    Score {
        instructions: String,
        criteria: Vec<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JevAnswer {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choice: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub noul: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
    pub confidence: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub probabilities: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JevResponse {
    pub model: String,
    pub answers: BTreeMap<String, JevAnswer>,
    pub tokens_used: u64,
    pub latency_ms: u64,
}

impl JevResponse {
    pub fn choice(&self, key: &str) -> Option<(&str, f64)> {
        let ans = self.answers.get(key)?;
        let val = ans.choice.as_deref()?;
        Some((val, ans.confidence))
    }

    pub fn noul(&self, key: &str) -> Option<f64> {
        self.answers.get(key)?.noul
    }

    pub fn score(&self, key: &str) -> Option<(f64, f64)> {
        let ans = self.answers.get(key)?;
        let val = ans.score?;
        Some((val, ans.confidence))
    }

    pub fn min_confidence(&self, keys: &[&str]) -> f64 {
        let mut min_conf = 1.0_f64;
        let mut seen = false;
        for key in keys {
            if let Some(ans) = self.answers.get(*key) {
                let c = match ans.kind.as_str() {
                    "noul" => ans.noul.map(|p| p.max(1.0 - p)).unwrap_or(ans.confidence),
                    _ => ans.confidence,
                };
                min_conf = min_conf.min(c);
                seen = true;
            }
        }
        if seen { min_conf } else { 0.0 }
    }
}

pub fn is_loopback_url(raw: &str) -> bool {
    let trimmed = raw.trim().to_ascii_lowercase();
    trimmed.starts_with("http://127.0.0.1")
        || trimmed.starts_with("http://localhost")
        || trimmed.starts_with("http://[::1]")
        || trimmed.starts_with("https://127.0.0.1")
        || trimmed.starts_with("https://localhost")
}

pub fn resolve_systemone_url(base_url: &str) -> String {
    let base = if base_url.trim().is_empty() {
        DEFAULT_JEV_BASE_URL
    } else {
        base_url.trim().trim_end_matches('/')
    };
    if base.ends_with("/v1/systemone") || base.ends_with("/api/v1/decide") {
        base.to_string()
    } else if base.ends_with("/v1") {
        format!("{base}/systemone")
    } else {
        format!("{base}/v1/systemone")
    }
}

pub fn call_systemone(
    cfg: &JevConfig,
    api_key: Option<&str>,
    timeout_sec: u64,
    state: &Value,
    questions: &BTreeMap<String, JevQuestion>,
) -> Result<JevResponse> {
    if questions.is_empty() {
        bail!("JEV 决策问题列表不能为空");
    }
    let model = if cfg.model.trim().is_empty() {
        DEFAULT_JEV_MODEL
    } else {
        cfg.model.trim()
    };
    let url = resolve_systemone_url(&cfg.base_url);
    let body = json!({
        "model": model,
        "state": state,
        "questions": questions,
    });

    let started = Instant::now();
    let mut req = ureq::post(&url)
        .set("Content-Type", "application/json")
        .timeout(Duration::from_secs(timeout_sec.clamp(5, 60)));
    if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
        req = req.set("Authorization", &format!("Bearer {key}"));
    }

    let resp = req
        .send_json(body)
        .with_context(|| format!("请求 JEV 决策模型服务失败 ({url})"))?;
    let latency_ms = started.elapsed().as_millis() as u64;
    let parsed: Value = resp.into_json().context("JEV 模型返回非 JSON 响应")?;

    let model_used = parsed["model"].as_str().unwrap_or(model).to_string();
    let in_tok = parsed["usage"]["input_tokens"].as_u64().unwrap_or(0);
    let out_tok = parsed["usage"]["output_tokens"].as_u64().unwrap_or(0);
    let total_tok = parsed["usage"]["total_tokens"]
        .as_u64()
        .unwrap_or_else(|| in_tok.saturating_add(out_tok));

    let answers_obj = parsed["answers"]
        .as_object()
        .context("JEV 响应缺少 answers 字段")?;
    let mut answers = BTreeMap::new();
    for (k, v) in answers_obj {
        let kind = v["type"].as_str().unwrap_or("").to_string();
        let choice = v["choice"]
            .as_str()
            .or_else(|| v["value"].as_str())
            .map(str::to_string);
        let noul = v["noul"].as_f64().or_else(|| {
            if kind == "noul" {
                v["value"].as_f64()
            } else {
                None
            }
        });
        let score = v["score"].as_f64().or_else(|| {
            if kind == "score" {
                v["value"].as_f64()
            } else {
                None
            }
        });
        let confidence = v["confidence"]
            .as_f64()
            .or_else(|| noul.map(|p| p.max(1.0 - p)))
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        let probabilities = v.get("probabilities").cloned();
        answers.insert(
            k.clone(),
            JevAnswer {
                kind,
                choice,
                noul,
                score,
                confidence,
                probabilities,
            },
        );
    }

    Ok(JevResponse {
        model: model_used,
        answers,
        tokens_used: total_tok,
        latency_ms,
    })
}
