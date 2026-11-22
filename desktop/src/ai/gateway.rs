use anyhow::{Context, Result, bail};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConfig {
    pub provider: String, // "openai", "deepseek", "qwen", "ollama", "claude"
    pub api_key: Option<String>,
    pub base_url: String,
    pub model_scanner: String,
    pub model_planner: String,
    pub model_watcher: String,
    pub model_reviewer: String,
    pub timeout_sec: u64,
    pub monthly_budget_tokens: u64,
    pub used_tokens: u64,
}

impl Default for LlmConfig {
    fn default() -> Self {
        let env_key = std::env::var("DEEPSEEK_API_KEY")
            .or_else(|_| std::env::var("OPENAI_API_KEY"))
            .or_else(|_| std::env::var("LLM_API_KEY"))
            .ok();
        let env_url = std::env::var("LLM_BASE_URL")
            .unwrap_or_else(|_| "https://api.deepseek.com/v1".to_string());
        Self {
            provider: "deepseek".to_string(),
            api_key: env_key,
            base_url: env_url,
            model_scanner: std::env::var("LLM_MODEL_SCANNER")
                .unwrap_or_else(|_| "deepseek-reasoner".to_string()),
            model_planner: std::env::var("LLM_MODEL_PLANNER")
                .unwrap_or_else(|_| "deepseek-reasoner".to_string()),
            model_watcher: std::env::var("LLM_MODEL_WATCHER")
                .unwrap_or_else(|_| "deepseek-chat".to_string()),
            model_reviewer: std::env::var("LLM_MODEL_REVIEWER")
                .unwrap_or_else(|_| "deepseek-reasoner".to_string()),
            timeout_sec: 30,
            monthly_budget_tokens: 2_000_000,
            used_tokens: 0,
        }
    }
}

pub struct LlmGateway {
    pub config: LlmConfig,
}

impl LlmGateway {
    pub fn new(config: LlmConfig) -> Self {
        Self { config }
    }

    pub fn get_model_for_role(&self, role: &str) -> &str {
        match role.to_lowercase().as_str() {
            "scanner" => &self.config.model_scanner,
            "planner" => &self.config.model_planner,
            "watcher" => &self.config.model_watcher,
            "reviewer" => &self.config.model_reviewer,
            _ => &self.config.model_planner,
        }
    }

    pub fn is_configured(&self) -> bool {
        self.config
            .api_key
            .as_ref()
            .map(|k| !k.trim().is_empty())
            .unwrap_or(false)
            || std::env::var("DEEPSEEK_API_KEY").is_ok()
            || std::env::var("OPENAI_API_KEY").is_ok()
            || std::env::var("LLM_API_KEY").is_ok()
    }

    pub fn complete(
        &mut self,
        role: &str,
        system_prompt: &str,
        user_prompt: &str,
    ) -> Result<String> {
        let key = match &self.config.api_key {
            Some(k) if !k.trim().is_empty() => k.clone(),
            _ => std::env::var("DEEPSEEK_API_KEY")
                .or_else(|_| std::env::var("OPENAI_API_KEY"))
                .or_else(|_| std::env::var("LLM_API_KEY"))
                .unwrap_or_default(),
        };

        if key.trim().is_empty() {
            // Offline fallback mode
            return Ok(String::new());
        }

        let model = self.get_model_for_role(role);
        let url = format!(
            "{}/chat/completions",
            self.config.base_url.trim_end_matches('/')
        );

        let body = json!({
            "model": model,
            "messages": [
                {"role": "system", "content": system_prompt},
                {"role": "user", "content": user_prompt}
            ],
            "temperature": 0.2,
            "stream": false
        });

        let resp = ureq::post(&url)
            .set("Authorization", &format!("Bearer {}", key))
            .set("Content-Type", "application/json")
            .timeout(Duration::from_secs(self.config.timeout_sec))
            .send_json(body);

        match resp {
            Ok(r) => {
                let resp_val: Value = r.into_json()?;
                if let Some(usage) = resp_val.get("usage") {
                    if let Some(tot) = usage.get("total_tokens").and_then(|v| v.as_u64()) {
                        self.config.used_tokens += tot;
                    }
                }
                let content = resp_val["choices"][0]["message"]["content"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                Ok(content)
            }
            Err(e) => {
                // If API call fails (network or quota), do not panic; return error for graceful local fallback
                bail!("LLM 网关调用失败: {}", e);
            }
        }
    }
}
