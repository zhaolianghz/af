use crate::ai::jev::{JevConfig, JevQuestion, JevResponse, call_systemone, is_loopback_url};
use anyhow::{Context, Result, bail};
use chrono::Utc;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

const KEYCHAIN_SERVICE: &str = "local.af-selector.llm-gateway";
const JEV_KEYCHAIN_ACCOUNT: &str = "jev";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GatewayModeTier {
    Strong,
    Fast,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmConfig {
    pub provider: String, // "deepseek" | "openai" | "qwen" | "anthropic" | "ollama" | "custom"
    pub base_url: String,
    pub model_strong: String, // harness / planner / reviewer
    pub model_fast: String,   // watcher
    pub timeout_sec: u64,
    pub monthly_budget_tokens: u64,
    pub used_tokens: u64,
    pub budget_month: String, // YYYY-MM
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_key_configured: Option<bool>,
    pub jev: JevConfig,
}

impl Default for LlmConfig {
    fn default() -> Self {
        let month = Utc::now().format("%Y-%m").to_string();
        Self {
            provider: "deepseek".to_string(),
            base_url: "https://api.deepseek.com/v1".to_string(),
            model_strong: std::env::var("LLM_MODEL_STRONG")
                .unwrap_or_else(|_| "deepseek-reasoner".to_string()),
            model_fast: std::env::var("LLM_MODEL_FAST")
                .unwrap_or_else(|_| "deepseek-chat".to_string()),
            timeout_sec: 35,
            monthly_budget_tokens: 2_000_000,
            used_tokens: 0,
            budget_month: month,
            has_key_configured: None,
            jev: JevConfig::default(),
        }
    }
}

impl LlmConfig {
    pub fn rollover_if_needed(&mut self) {
        let now_month = Utc::now().format("%Y-%m").to_string();
        if self.budget_month != now_month {
            self.budget_month = now_month;
            self.used_tokens = 0;
        }
    }

    pub fn with_key_status(mut self) -> Self {
        self.rollover_if_needed();
        self.has_key_configured =
            Some(load_api_key(&self.provider).is_some() || self.provider == "ollama");
        self.jev.has_key_configured =
            Some(load_jev_api_key().is_some() || is_loopback_url(&self.jev.base_url));
        self
    }

    pub fn model_for_tier(&self, tier: GatewayModeTier) -> &str {
        match tier {
            GatewayModeTier::Strong => &self.model_strong,
            GatewayModeTier::Fast => &self.model_fast,
        }
    }
}

pub fn save_api_key(provider: &str, api_key: &str) -> Result<()> {
    let trimmed = api_key.trim();
    #[cfg(target_os = "macos")]
    {
        if trimmed.is_empty() {
            let _ =
                security_framework::passwords::delete_generic_password(KEYCHAIN_SERVICE, provider);
            return Ok(());
        }
        security_framework::passwords::set_generic_password(
            KEYCHAIN_SERVICE,
            provider,
            trimmed.as_bytes(),
        )
        .context("无法将 LLM API Key 写入 macOS 钥匙串")?;
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (provider, trimmed);
        bail!("当前系统未启用 macOS 钥匙串，请通过环境变量配置 LLM API Key")
    }
}

pub fn save_jev_api_key(api_key: &str) -> Result<()> {
    let trimmed = api_key.trim();
    #[cfg(target_os = "macos")]
    {
        if trimmed.is_empty() {
            let _ = security_framework::passwords::delete_generic_password(
                KEYCHAIN_SERVICE,
                JEV_KEYCHAIN_ACCOUNT,
            );
            return Ok(());
        }
        security_framework::passwords::set_generic_password(
            KEYCHAIN_SERVICE,
            JEV_KEYCHAIN_ACCOUNT,
            trimmed.as_bytes(),
        )
        .context("无法将 JEV API Key 写入 macOS 钥匙串")?;
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = trimmed;
        bail!("当前系统未启用 macOS 钥匙串，请通过 JEV_API_KEY 环境变量配置密钥")
    }
}

pub fn load_jev_api_key() -> Option<String> {
    #[cfg(all(target_os = "macos", not(test)))]
    if let Ok(bytes) =
        security_framework::passwords::get_generic_password(KEYCHAIN_SERVICE, JEV_KEYCHAIN_ACCOUNT)
        && let Ok(text) = String::from_utf8(bytes)
        && !text.trim().is_empty()
    {
        return Some(text.trim().to_string());
    }
    std::env::var("TYPESAFE_API_KEY")
        .or_else(|_| std::env::var("JEV_API_KEY"))
        .ok()
        .filter(|s| !s.trim().is_empty())
}

pub fn load_api_key(provider: &str) -> Option<String> {
    #[cfg(all(target_os = "macos", not(test)))]
    if let Ok(bytes) =
        security_framework::passwords::get_generic_password(KEYCHAIN_SERVICE, provider)
        && let Ok(text) = String::from_utf8(bytes)
        && !text.trim().is_empty()
    {
        return Some(text.trim().to_string());
    }
    let env_var = match provider {
        "anthropic" => std::env::var("ANTHROPIC_API_KEY").ok(),
        "deepseek" => std::env::var("DEEPSEEK_API_KEY")
            .or_else(|_| std::env::var("LLM_API_KEY"))
            .ok(),
        _ => std::env::var("OPENAI_API_KEY")
            .or_else(|_| std::env::var("DEEPSEEK_API_KEY"))
            .or_else(|_| std::env::var("LLM_API_KEY"))
            .ok(),
    };
    env_var.filter(|s| !s.trim().is_empty())
}

pub fn mask_secret_hint(secret: &str) -> String {
    if secret.len() <= 8 {
        "***".into()
    } else {
        format!("{}...{}", &secret[..4], &secret[secret.len() - 4..])
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallDirective {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone)]
pub struct LlmReply {
    pub content: String,
    pub tool_calls: Vec<ToolCallDirective>,
    pub tokens_used: u64,
    pub model_used: String,
}

pub struct LlmGateway {
    pub config: LlmConfig,
}

fn to_wire_tool_name(name: &str) -> String {
    name.replace('.', "_")
}

fn from_wire_tool_name(raw_name: &str, tools: &[ToolSpec]) -> String {
    tools
        .iter()
        .find(|t| to_wire_tool_name(&t.name) == raw_name || t.name == raw_name)
        .map(|t| t.name.clone())
        .unwrap_or_else(|| raw_name.to_string())
}

fn normalize_chat_messages(messages: &[ChatMessage]) -> Vec<ChatMessage> {
    let mut out: Vec<ChatMessage> = Vec::new();
    for m in messages {
        if m.content.trim().is_empty() {
            continue;
        }
        let role = if m.role == "assistant" {
            "assistant"
        } else {
            "user"
        };
        if let Some(last) = out.last_mut()
            && last.role == role
        {
            last.content.push_str("\n\n");
            last.content.push_str(m.content.trim());
        } else {
            out.push(ChatMessage {
                role: role.to_string(),
                content: m.content.clone(),
            });
        }
    }
    out
}

impl LlmGateway {
    pub fn new(mut config: LlmConfig) -> Self {
        config.rollover_if_needed();
        Self { config }
    }

    pub fn budget_exhausted(&self) -> bool {
        self.config.provider != "ollama"
            && self.config.monthly_budget_tokens > 0
            && self.config.used_tokens >= self.config.monthly_budget_tokens
    }

    pub fn is_online_ready(&self) -> bool {
        if self.budget_exhausted() {
            return false;
        }
        self.config.provider == "ollama" || load_api_key(&self.config.provider).is_some()
    }

    pub fn jev_budget_exhausted(&self) -> bool {
        !is_loopback_url(&self.config.jev.base_url)
            && self.config.monthly_budget_tokens > 0
            && self.config.used_tokens >= self.config.monthly_budget_tokens
    }

    pub fn is_jev_ready(&self) -> bool {
        if !self.config.jev.enabled || self.jev_budget_exhausted() {
            return false;
        }
        if self.config.jev.base_url.trim().is_empty() || self.config.jev.model.trim().is_empty() {
            return false;
        }
        load_jev_api_key().is_some() || is_loopback_url(&self.config.jev.base_url)
    }

    fn record_tokens(&mut self, wb_conn: Option<&Connection>, tokens: u64) -> Result<()> {
        if tokens == 0 {
            return Ok(());
        }
        self.config.used_tokens = self.config.used_tokens.saturating_add(tokens);
        if let Some(conn) = wb_conn {
            let val = serde_json::to_value(&self.config)?;
            let now = Utc::now().to_rfc3339();
            let _ = conn.execute(
                "INSERT INTO app_settings (key, value_json, updated_at) VALUES ('llm_gateway_config', ?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value_json=excluded.value_json, updated_at=excluded.updated_at",
                rusqlite::params![val.to_string(), now],
            );
        }
        Ok(())
    }

    pub fn decide_with_jev(
        &mut self,
        wb_conn: Option<&Connection>,
        state: &Value,
        questions: &BTreeMap<String, JevQuestion>,
    ) -> Result<JevResponse> {
        self.config.rollover_if_needed();
        if !self.config.jev.enabled {
            bail!("JEV 决策模型未启用");
        }
        if self.jev_budget_exhausted() {
            bail!(
                "本月 Token 预算已熔断（已用 {} / 上限 {}）",
                self.config.used_tokens,
                self.config.monthly_budget_tokens
            );
        }
        let key = load_jev_api_key();
        if key.is_none() && !is_loopback_url(&self.config.jev.base_url) {
            bail!("未配置 JEV API Key");
        }
        let resp = call_systemone(
            &self.config.jev,
            key.as_deref(),
            self.config.timeout_sec.min(15),
            state,
            questions,
        )?;
        self.record_tokens(wb_conn, resp.tokens_used)?;
        Ok(resp)
    }

    pub fn complete(
        &mut self,
        wb_conn: Option<&Connection>,
        tier: GatewayModeTier,
        system_prompt: &str,
        messages: &[ChatMessage],
        tools: &[ToolSpec],
    ) -> Result<LlmReply> {
        self.config.rollover_if_needed();
        if self.budget_exhausted() {
            bail!(
                "本月 Token 预算已熔断（已用 {} / 上限 {}），已切换为确定性引擎模式",
                self.config.used_tokens,
                self.config.monthly_budget_tokens
            );
        }

        let key = if self.config.provider == "ollama" {
            load_api_key("ollama").unwrap_or_else(|| "ollama".into())
        } else {
            match load_api_key(&self.config.provider) {
                Some(k) => k,
                None => {
                    return Ok(LlmReply {
                        content: String::new(),
                        tool_calls: Vec::new(),
                        tokens_used: 0,
                        model_used: "deterministic-fallback".into(),
                    });
                }
            }
        };

        let model = self.config.model_for_tier(tier).to_string();
        let reply = if self.config.provider == "anthropic" {
            self.call_anthropic(&key, &model, system_prompt, messages, tools)?
        } else {
            self.call_openai_compat(&key, &model, system_prompt, messages, tools)?
        };

        self.record_tokens(wb_conn, reply.tokens_used)?;

        Ok(reply)
    }

    pub fn list_models(&self, override_key: Option<&str>) -> Result<(Vec<String>, u64)> {
        let key = override_key
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| load_api_key(&self.config.provider))
            .or_else(|| (self.config.provider == "ollama").then(|| "ollama".to_string()))
            .context("请先填写 API Key（或先保存过 Key 到系统 Keychain）")?;

        let base = self.config.base_url.trim().trim_end_matches('/');
        if base.is_empty() {
            bail!("请先填写有效的 API Base URL");
        }
        let url = format!("{base}/models");
        let started = std::time::Instant::now();
        let req =
            ureq::get(&url).timeout(Duration::from_secs(self.config.timeout_sec.clamp(5, 20)));
        let req = if self.config.provider == "anthropic" {
            req.set("x-api-key", &key)
                .set("anthropic-version", "2023-06-01")
        } else {
            req.set("Authorization", &format!("Bearer {key}"))
        };

        let resp = match req.call() {
            Ok(r) => r,
            Err(ureq::Error::Status(code, r)) => {
                let body = r.into_string().unwrap_or_default();
                bail!("连接测试失败 (HTTP {code}): {body}");
            }
            Err(e) => bail!("无法连接模型服务：{e}"),
        };
        let latency_ms = started.elapsed().as_millis() as u64;
        let parsed: Value = resp.into_json().context("模型列表返回非 JSON 响应")?;

        let mut models = Vec::new();
        if let Some(arr) = parsed["data"].as_array() {
            for item in arr {
                if let Some(id) = item["id"].as_str().filter(|s| !s.trim().is_empty()) {
                    models.push(id.trim().to_string());
                }
            }
        } else if let Some(arr) = parsed["models"].as_array() {
            for item in arr {
                if let Some(id) = item["id"]
                    .as_str()
                    .or_else(|| item["name"].as_str())
                    .filter(|s| !s.trim().is_empty())
                {
                    models.push(id.trim().to_string());
                }
            }
        }
        models.sort();
        models.dedup();
        if models.is_empty() {
            bail!("服务已连通，但未返回可用模型列表");
        }
        Ok((models, latency_ms))
    }

    fn call_openai_compat(
        &self,
        key: &str,
        model: &str,
        system_prompt: &str,
        messages: &[ChatMessage],
        tools: &[ToolSpec],
    ) -> Result<LlmReply> {
        let base = self.config.base_url.trim().trim_end_matches('/');
        let url = format!("{base}/chat/completions");
        let mut msg_arr = vec![json!({"role": "system", "content": system_prompt})];
        for m in normalize_chat_messages(messages) {
            msg_arr.push(json!({"role": m.role, "content": m.content}));
        }

        let mut body = json!({
            "model": model,
            "messages": msg_arr,
            "temperature": 0.2,
            "stream": false
        });
        if !tools.is_empty() {
            let tool_defs: Vec<Value> = tools
                .iter()
                .map(|t| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": to_wire_tool_name(&t.name),
                            "description": t.description,
                            "parameters": t.parameters
                        }
                    })
                })
                .collect();
            body["tools"] = json!(tool_defs);
        }

        let resp = match ureq::post(&url)
            .set("Authorization", &format!("Bearer {key}"))
            .set("Content-Type", "application/json")
            .timeout(Duration::from_secs(self.config.timeout_sec.max(10)))
            .send_json(body)
        {
            Ok(r) => r,
            Err(ureq::Error::Status(code, r)) => {
                let err_body = r.into_string().unwrap_or_default();
                bail!("模型服务返回 HTTP {code}: {err_body}");
            }
            Err(e) => bail!("请求模型服务失败: {e}"),
        };

        let parsed: Value = resp.into_json().context("模型返回非 JSON 响应")?;
        let tokens = parsed["usage"]["total_tokens"].as_u64().unwrap_or(0);
        let msg = &parsed["choices"][0]["message"];
        let content = msg["content"].as_str().unwrap_or("").to_string();
        let mut tool_calls = Vec::new();
        if let Some(arr) = msg["tool_calls"].as_array() {
            for tc in arr {
                let id = tc["id"].as_str().unwrap_or("call_0").to_string();
                let raw_name = tc["function"]["name"].as_str().unwrap_or("");
                let name = from_wire_tool_name(raw_name, tools);
                let args_str = tc["function"]["arguments"].as_str().unwrap_or("{}");
                let arguments = serde_json::from_str(args_str).unwrap_or(json!({}));
                if !name.is_empty() {
                    tool_calls.push(ToolCallDirective {
                        id,
                        name,
                        arguments,
                    });
                }
            }
        }
        Ok(LlmReply {
            content,
            tool_calls,
            tokens_used: tokens,
            model_used: model.to_string(),
        })
    }

    fn call_anthropic(
        &self,
        key: &str,
        model: &str,
        system_prompt: &str,
        messages: &[ChatMessage],
        tools: &[ToolSpec],
    ) -> Result<LlmReply> {
        let base = if self.config.base_url.trim().is_empty() {
            "https://api.anthropic.com/v1"
        } else {
            self.config.base_url.trim().trim_end_matches('/')
        };
        let url = format!("{base}/messages");
        let msg_arr: Vec<Value> = normalize_chat_messages(messages)
            .into_iter()
            .map(|m| json!({"role": m.role, "content": m.content}))
            .collect();
        let mut body = json!({
            "model": model,
            "max_tokens": 2048,
            "system": system_prompt,
            "messages": msg_arr,
        });
        if !tools.is_empty() {
            let tool_defs: Vec<Value> = tools
                .iter()
                .map(|t| {
                    json!({
                        "name": to_wire_tool_name(&t.name),
                        "description": t.description,
                        "input_schema": t.parameters
                    })
                })
                .collect();
            body["tools"] = json!(tool_defs);
        }

        let resp = match ureq::post(&url)
            .set("x-api-key", key)
            .set("anthropic-version", "2023-06-01")
            .set("Content-Type", "application/json")
            .timeout(Duration::from_secs(self.config.timeout_sec.max(10)))
            .send_json(body)
        {
            Ok(r) => r,
            Err(ureq::Error::Status(code, r)) => {
                let err_body = r.into_string().unwrap_or_default();
                bail!("Anthropic 服务返回 HTTP {code}: {err_body}");
            }
            Err(e) => bail!("请求 Anthropic Claude 接口失败: {e}"),
        };

        let parsed: Value = resp.into_json().context("Claude 返回非 JSON 响应")?;
        let in_tok = parsed["usage"]["input_tokens"].as_u64().unwrap_or(0);
        let out_tok = parsed["usage"]["output_tokens"].as_u64().unwrap_or(0);

        let mut text_parts = Vec::new();
        let mut tool_calls = Vec::new();
        if let Some(blocks) = parsed["content"].as_array() {
            for b in blocks {
                match b["type"].as_str() {
                    Some("text") => {
                        if let Some(t) = b["text"].as_str() {
                            text_parts.push(t.to_string());
                        }
                    }
                    Some("tool_use") => {
                        let id = b["id"].as_str().unwrap_or("call_0").to_string();
                        let raw_name = b["name"].as_str().unwrap_or("");
                        let name = from_wire_tool_name(raw_name, tools);
                        let arguments = b["input"].clone();
                        if !name.is_empty() {
                            tool_calls.push(ToolCallDirective {
                                id,
                                name,
                                arguments,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(LlmReply {
            content: text_parts.join("\n"),
            tool_calls,
            tokens_used: in_tok + out_tok,
            model_used: model.to_string(),
        })
    }
}
