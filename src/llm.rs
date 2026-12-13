//! Unified LLM provider: OpenAI-compatible chat API + model discovery.
//!
//! Resolution order (first hit wins):
//! 1. Explicit overrides (GUI settings / `--model` triple).
//! 2. opencode config (`~/.config/opencode/opencode.json`): `model: "provider/id"`
//!    resolved against `provider.<name>.options.baseURL`.
//! 3. Ollama local default (`http://127.0.0.1:11434/v1`, model `llama3.1`).
//!
//! Auth note: opencode's own `auth.json` (OAuth/device flow of the Bun binary)
//! is intentionally NOT read — copy a plain API key via env or `zlite --auth set`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Resolved endpoint a provider call needs. No secrets stored here by default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmEndpoint {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    /// Where this came from: `settings` | `opencode:<ref>` | `ollama-default` | `manual`.
    #[serde(default)]
    pub source: String,
}

impl LlmEndpoint {
    pub fn is_stub(&self) -> bool {
        self.base_url.is_empty() || self.model.is_empty()
    }

    pub fn with_source(mut self, s: &str) -> Self {
        self.source = s.to_string();
        self
    }
}

/// Parse `model: "provider/id"` from opencode.json. Returns (provider, id).
pub fn parse_opencode_model(s: &str) -> Option<(String, String)> {
    let (p, m) = s.split_once('/')?;
    if p.trim().is_empty() || m.trim().is_empty() {
        return None;
    }
    Some((p.trim().to_string(), m.trim().to_string()))
}

fn opencode_config_path() -> Option<PathBuf> {
    std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .filter(|h| !h.trim().is_empty())
        .map(|h| {
            PathBuf::from(h)
                .join(".config")
                .join("opencode")
                .join("opencode.json")
        })
}

/// opencode config subset we read.
#[derive(Debug, Default, Deserialize)]
struct OpencodeConfig {
    #[serde(default)]
    model: String,
    #[serde(default)]
    provider: std::collections::HashMap<String, OpencodeProvider>,
}

#[derive(Debug, Default, Deserialize)]
struct OpencodeProvider {
    #[serde(default)]
    options: OpencodeOptions,
    /// omp format: `models: { "model-id": { "name": ... } }`.
    #[serde(default)]
    models: std::collections::HashMap<String, serde_json::Value>,
}

#[derive(Debug, Default, Deserialize)]
struct OpencodeOptions {
    #[serde(default, rename = "baseURL")]
    base_url: String,
    // apiKey placeholder (e.g. ___NAME_API_KEY___) intentionally ignored:
    // real keys come from env/keychain/settings, never from opencode.json.
}

/// Resolve the endpoint. `overrides`: (base_url, api_key, model) — empty = unset.
pub fn resolve_endpoint(overrides: (&str, &str, &str)) -> LlmEndpoint {
    let (o_url, o_key, o_model) = overrides;
    if !o_url.trim().is_empty() && !o_model.trim().is_empty() {
        return LlmEndpoint {
            base_url: o_url.trim().trim_end_matches('/').to_string(),
            api_key: o_key.trim().to_string(),
            model: o_model.trim().to_string(),
            source: "settings".into(),
        };
    }
    if let Some((mref, url)) = opencode_model_info() {
        if let Some((_prov, id)) = parse_opencode_model(&mref) {
            return LlmEndpoint {
                base_url: url,
                api_key: o_key.trim().to_string(),
                model: if !o_model.trim().is_empty() {
                    o_model.trim().to_string()
                } else {
                    id
                },
                source: format!("opencode:{mref}"),
            };
        }
    }
    LlmEndpoint {
        base_url: "http://127.0.0.1:11434/v1".into(),
        api_key: "ollama".into(),
        model: std::env::var("OLLAMA_MODEL").unwrap_or_else(|_| "llama3.1".into()),
        source: "ollama-default".into(),
    }
}

/// Read `I_ALO_LLM_<name>`, falling back to the pre-rename `CTDOZ_<name>`; empty counts as unset.
pub fn llm_env(name: &str) -> Option<String> {
    [format!("I_ALO_LLM_{name}"), format!("CTDOZ_{name}")]
        .iter()
        .filter_map(|var| std::env::var(var).ok())
        .find(|v| !v.trim().is_empty())
}

/// Resolve an endpoint only from explicit settings or `I_ALO_LLM_BASE_URL` / `I_ALO_LLM_MODEL`.
///
/// Unlike [`resolve_endpoint`] it never falls back to opencode.json or a local Ollama, so
/// the host a user consented to is the host that receives their messages. Returns `None`
/// when the base URL or model is missing or the URL is not `http(s)`.
pub fn resolve_endpoint_strict(base_url: &str, api_key: &str, model: &str) -> Option<LlmEndpoint> {
    let env_url = llm_env("BASE_URL").unwrap_or_default();
    let env_model = llm_env("MODEL").unwrap_or_default();
    let (url, url_from_env) = if env_url.trim().is_empty() {
        (base_url.trim(), false)
    } else {
        (env_url.trim(), true)
    };
    let model = if env_model.trim().is_empty() {
        model.trim()
    } else {
        env_model.trim()
    };
    let parsed = reqwest::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || model.is_empty()
    {
        return None;
    }
    Some(LlmEndpoint {
        base_url: url.trim_end_matches('/').to_string(),
        api_key: api_key.trim().to_string(),
        model: model.to_string(),
        source: if url_from_env { "env" } else { "settings" }.into(),
    })
}

/// Host part of the endpoint URL (`api.deepseek.com`), or empty when unparsable.
pub fn endpoint_host(ep: &LlmEndpoint) -> String {
    reqwest::Url::parse(&ep.base_url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default()
}

/// True when `base_url` targets Google's native Generative Language REST API (not `/openai`).
pub fn is_google_native_endpoint(base_url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(base_url.trim()) else {
        return false;
    };
    let is_google_host = parsed
        .host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("generativelanguage.googleapis.com"));
    is_google_host && !parsed.path().to_ascii_lowercase().contains("/openai")
}

/// True when `model` names a Google Gemma family model (which rejects system role & JSON mime).
pub fn is_gemma_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    lower.starts_with("gemma") || lower.contains("/gemma")
}

/// True when `host` is loopback, RFC1918 LAN, link-local, or Tailscale CGNAT (`100.64.0.0/10`).
pub fn is_local_or_private_host(host: &str) -> bool {
    let h = host.trim().trim_start_matches('[').trim_end_matches(']');
    if h.eq_ignore_ascii_case("localhost") || h == "::1" {
        return true;
    }
    match h.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v4)) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || (v4.octets()[0] == 100 && (64..=127).contains(&v4.octets()[1]))
        }
        Ok(std::net::IpAddr::V6(v6)) => v6.is_loopback() || ((v6.segments()[0] & 0xfe00) == 0xfc00),
        Err(_) => false,
    }
}

fn google_api_root(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if let Some((root, _)) = trimmed.split_once("/models/") {
        root.trim_end_matches('/').to_string()
    } else {
        trimmed.to_string()
    }
}

/// One message of a chat request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChatMsg {
    pub role: &'static str,
    pub content: String,
}

impl ChatMsg {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system",
            content: content.into(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user",
            content: content.into(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: "assistant",
            content: content.into(),
        }
    }
}

/// Per-call options for [`chat`].
#[derive(Debug, Clone)]
pub struct ChatOpts {
    /// Ask for `response_format: json_object` (providers that lack it answer HTTP 400).
    pub json_mode: bool,
    pub max_tokens: Option<u32>,
    pub temperature: Option<f32>,
    pub timeout: std::time::Duration,
    /// Stable `x-opencode-session` value; OpenCode Go asks clients to send one per session.
    pub session_id: Option<String>,
}

impl Default for ChatOpts {
    fn default() -> Self {
        Self {
            json_mode: false,
            max_tokens: None,
            temperature: None,
            timeout: std::time::Duration::from_secs(120),
            session_id: None,
        }
    }
}

/// Completion text plus what the provider reported about the call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatReply {
    pub content: String,
    /// Model the provider says answered; empty when not reported.
    pub model: String,
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    /// `choices[0].finish_reason` (`stop`, `length`, ...), when the provider reports it.
    pub finish_reason: Option<String>,
}

/// Why an LLM call failed; decides between retrying, backing off and pausing.
///
/// Messages are Vietnamese and never include the response body, which may echo the prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LlmError {
    NotConfigured,
    Network { timeout: bool },
    RateLimit { retry_after_secs: Option<u64> },
    Auth(u16),
    BadRequest(u16),
    Server(u16),
    InvalidResponse(&'static str),
}

impl LlmError {
    /// Transient failures worth retrying later: network, rate limit, 5xx.
    pub fn is_transient(&self) -> bool {
        matches!(
            self,
            Self::Network { .. } | Self::RateLimit { .. } | Self::Server(_)
        )
    }
}

impl std::fmt::Display for LlmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotConfigured => write!(f, "Chưa cấu hình AI (thiếu Base URL hoặc model)"),
            Self::Network { timeout: true } => {
                write!(f, "AI không phản hồi kịp (hết thời gian chờ)")
            }
            Self::Network { timeout: false } => write!(f, "Không kết nối được tới máy chủ AI"),
            Self::RateLimit {
                retry_after_secs: Some(s),
            } => {
                write!(f, "AI báo gọi quá nhanh, thử lại sau {s} giây")
            }
            Self::RateLimit {
                retry_after_secs: None,
            } => write!(f, "AI báo gọi quá nhanh, thử lại sau"),
            Self::Auth(code) => write!(f, "API key bị từ chối (HTTP {code})"),
            Self::BadRequest(code) => write!(
                f,
                "Máy chủ AI từ chối yêu cầu (HTTP {code}); kiểm tra model"
            ),
            Self::Server(code) => write!(f, "Máy chủ AI lỗi (HTTP {code})"),
            Self::InvalidResponse(what) => write!(f, "Phản hồi AI không hợp lệ: {what}"),
        }
    }
}

impl std::error::Error for LlmError {}

/// Map a non-success HTTP status (and its `Retry-After` header) to an [`LlmError`].
pub fn classify_status(status: u16, retry_after: Option<&str>) -> LlmError {
    match status {
        401 | 403 => LlmError::Auth(status),
        429 => LlmError::RateLimit {
            retry_after_secs: retry_after.and_then(|v| v.trim().parse::<u64>().ok()),
        },
        500..=599 => LlmError::Server(status),
        _ => LlmError::BadRequest(status),
    }
}

/// Extract the completion from an OpenAI-compatible `/chat/completions` response body.
///
/// # Errors
/// Returns [`LlmError::InvalidResponse`] when `choices[0].message.content` is missing.
pub fn parse_chat_reply(body: &serde_json::Value) -> Result<ChatReply, LlmError> {
    let choice = body
        .get("choices")
        .and_then(|c| c.get(0))
        .ok_or(LlmError::InvalidResponse(
            "thiếu choices[0].message.content",
        ))?;
    let finish_reason = choice
        .get("finish_reason")
        .and_then(|f| f.as_str())
        .map(str::to_string);
    let raw_content =
        choice
            .get("message")
            .and_then(|m| m.get("content"))
            .ok_or(LlmError::InvalidResponse(
                "thiếu choices[0].message.content",
            ))?;
    let content = if let Some(s) = raw_content.as_str() {
        s.to_string()
    } else if let Some(parts) = raw_content.as_array() {
        parts
            .iter()
            .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
            .collect::<Vec<_>>()
            .join("")
    } else if raw_content.is_null() && finish_reason.as_deref() == Some("length") {
        String::new()
    } else {
        return Err(LlmError::InvalidResponse(
            "thiếu choices[0].message.content",
        ));
    };
    let usage = body.get("usage");
    let tokens = |k: &str| usage.and_then(|u| u.get(k)).and_then(|v| v.as_u64());
    Ok(ChatReply {
        content,
        model: body
            .get("model")
            .and_then(|m| m.as_str())
            .unwrap_or_default()
            .to_string(),
        prompt_tokens: tokens("prompt_tokens"),
        completion_tokens: tokens("completion_tokens"),
        finish_reason,
    })
}

/// Extract the completion from a Google Generative Language `:generateContent` response body.
///
/// Skips reasoning parts marked `"thought": true` (used by Gemma 4 and Gemini thinking models).
///
/// # Errors
/// Returns [`LlmError::InvalidResponse`] when `candidates[0].content` is missing.
pub fn parse_google_reply(
    body: &serde_json::Value,
    fallback_model: &str,
) -> Result<ChatReply, LlmError> {
    let candidate = body
        .get("candidates")
        .and_then(|c| c.get(0))
        .ok_or(LlmError::InvalidResponse("thiếu candidates[0].content"))?;
    let finish_reason = candidate
        .get("finishReason")
        .and_then(|f| f.as_str())
        .map(|r| match r {
            "MAX_TOKENS" => "length".to_string(),
            "STOP" => "stop".to_string(),
            other => other.to_ascii_lowercase(),
        });
    let parts = candidate
        .get("content")
        .and_then(|c| c.get("parts"))
        .and_then(|p| p.as_array());
    let content = match parts {
        Some(items) => items
            .iter()
            .filter(|p| p.get("thought").and_then(|v| v.as_bool()) != Some(true))
            .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
            .collect::<Vec<_>>()
            .join(""),
        None if finish_reason.as_deref() == Some("length") => String::new(),
        None => return Err(LlmError::InvalidResponse("thiếu candidates[0].content")),
    };
    let usage = body.get("usageMetadata");
    let prompt_tokens = usage
        .and_then(|u| u.get("promptTokenCount"))
        .and_then(|v| v.as_u64());
    let cand_toks = usage
        .and_then(|u| u.get("candidatesTokenCount"))
        .and_then(|v| v.as_u64());
    let thought_toks = usage
        .and_then(|u| u.get("thoughtsTokenCount"))
        .and_then(|v| v.as_u64());
    let completion_tokens = match (cand_toks, thought_toks) {
        (None, None) => None,
        (c, t) => Some(c.unwrap_or(0) + t.unwrap_or(0)),
    };
    let model = body
        .get("modelVersion")
        .and_then(|m| m.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_model)
        .to_string();
    Ok(ChatReply {
        content,
        model,
        prompt_tokens,
        completion_tokens,
        finish_reason,
    })
}

impl ChatReply {
    /// A reasoning model (DeepSeek V4, o-series) spent the whole `max_tokens` budget on hidden
    /// reasoning and returned no answer.
    pub fn ran_out_of_tokens(&self) -> bool {
        self.content.trim().is_empty() && self.finish_reason.as_deref() == Some("length")
    }
}

fn http_client() -> Result<&'static reqwest::Client, LlmError> {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    if let Some(c) = CLIENT.get() {
        return Ok(c);
    }
    let built = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        .user_agent(concat!("i-alo/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| LlmError::Network { timeout: false })?;
    Ok(CLIENT.get_or_init(|| built))
}

/// Build the Google Generative Language `:generateContent` URL for `base_url` and `model`.
pub fn google_generate_url(base_url: &str, model: &str) -> String {
    let root = google_api_root(base_url);
    let model_id = model.trim().strip_prefix("models/").unwrap_or(model.trim());
    format!("{root}/models/{model_id}:generateContent")
}

/// Build the JSON request body for Google `:generateContent`, folding system instructions
/// into the first user turn and omitting `responseMimeType` for Gemma models.
pub fn build_google_request_body(
    model: &str,
    msgs: &[ChatMsg],
    opts: &ChatOpts,
) -> serde_json::Value {
    let model_id = model.trim().strip_prefix("models/").unwrap_or(model.trim());
    let gemma = is_gemma_model(model_id);
    let system_text = msgs
        .iter()
        .filter(|m| m.role == "system" && !m.content.trim().is_empty())
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut contents: Vec<serde_json::Value> = Vec::new();
    let mut folded = false;
    for m in msgs.iter().filter(|m| m.role != "system") {
        let role = if m.role == "assistant" {
            "model"
        } else {
            "user"
        };
        let text = if gemma && !folded && role == "user" && !system_text.is_empty() {
            folded = true;
            format!("{system_text}\n\n{}", m.content)
        } else {
            m.content.clone()
        };
        contents.push(serde_json::json!({
            "role": role,
            "parts": [{"text": text}],
        }));
    }
    if gemma && !folded && !system_text.is_empty() {
        contents.insert(
            0,
            serde_json::json!({
                "role": "user",
                "parts": [{"text": system_text}],
            }),
        );
    }
    let mut body = serde_json::json!({ "contents": contents });
    if !gemma && !system_text.is_empty() {
        body["systemInstruction"] = serde_json::json!({
            "parts": [{"text": system_text}],
        });
    }
    let mut gen_cfg = serde_json::Map::new();
    if let Some(n) = opts.max_tokens {
        gen_cfg.insert("maxOutputTokens".into(), n.into());
    }
    if let Some(t) = opts.temperature {
        gen_cfg.insert("temperature".into(), serde_json::json!(t));
    }
    if opts.json_mode && !gemma {
        gen_cfg.insert(
            "responseMimeType".into(),
            serde_json::Value::String("application/json".into()),
        );
    }
    if !gen_cfg.is_empty() {
        body["generationConfig"] = serde_json::Value::Object(gen_cfg);
    }
    body
}

async fn chat_google_native(
    ep: &LlmEndpoint,
    msgs: &[ChatMsg],
    opts: ChatOpts,
) -> Result<ChatReply, LlmError> {
    let model_id = ep
        .model
        .trim()
        .strip_prefix("models/")
        .unwrap_or(ep.model.trim());
    let body = build_google_request_body(model_id, msgs, &opts);
    let mut req = http_client()?
        .post(google_generate_url(&ep.base_url, model_id))
        .timeout(opts.timeout)
        .json(&body);
    if !ep.api_key.is_empty() {
        req = req.header("x-goog-api-key", &ep.api_key);
    }
    let resp = req.send().await.map_err(|e| LlmError::Network {
        timeout: e.is_timeout(),
    })?;
    let status = resp.status();
    if !status.is_success() {
        let retry_after = resp
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        return Err(classify_status(status.as_u16(), retry_after.as_deref()));
    }
    let v: serde_json::Value = resp
        .json()
        .await
        .map_err(|_| LlmError::InvalidResponse("không phải JSON"))?;
    parse_google_reply(&v, model_id)
}

/// One LLM completion call (OpenAI-compatible `/chat/completions`, or Google native `:generateContent`).
///
/// # Errors
/// Returns [`LlmError`] for a stub endpoint, transport failures, non-2xx statuses and
/// malformed provider responses.
pub async fn chat(
    ep: &LlmEndpoint,
    msgs: &[ChatMsg],
    opts: ChatOpts,
) -> Result<ChatReply, LlmError> {
    if ep.is_stub() {
        return Err(LlmError::NotConfigured);
    }
    if is_google_native_endpoint(&ep.base_url) {
        return chat_google_native(ep, msgs, opts).await;
    }
    let mut body = serde_json::json!({
        "model": ep.model,
        "stream": false,
        "messages": msgs,
    });
    if let Some(n) = opts.max_tokens {
        body["max_tokens"] = n.into();
    }
    if let Some(t) = opts.temperature {
        body["temperature"] = serde_json::json!(t);
    }
    if opts.json_mode {
        body["response_format"] = serde_json::json!({"type": "json_object"});
    }
    let mut req = http_client()?
        .post(format!("{}/chat/completions", ep.base_url))
        .timeout(opts.timeout)
        .json(&body);
    if !ep.api_key.is_empty() {
        req = req.bearer_auth(&ep.api_key);
    }
    if let Some(session) = opts.session_id.as_deref() {
        req = req.header("x-opencode-session", session);
    }
    let resp = req.send().await.map_err(|e| LlmError::Network {
        timeout: e.is_timeout(),
    })?;
    let status = resp.status();
    if !status.is_success() {
        let retry_after = resp
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        return Err(classify_status(status.as_u16(), retry_after.as_deref()));
    }
    let v: serde_json::Value = resp
        .json()
        .await
        .map_err(|_| LlmError::InvalidResponse("không phải JSON"))?;
    parse_chat_reply(&v)
}

/// Result of [`test_connection`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmTestReport {
    pub host: String,
    pub model: String,
    pub latency_ms: u128,
}

/// Send one tiny completion to check the endpoint, key and model together.
///
/// # Errors
/// Returns the [`LlmError`] of the probe call.
pub async fn test_connection(ep: &LlmEndpoint) -> Result<LlmTestReport, LlmError> {
    let started = std::time::Instant::now();
    let opts = ChatOpts {
        max_tokens: Some(512),
        temperature: Some(0.0),
        timeout: std::time::Duration::from_secs(45),
        session_id: Some("i-alo-connection-test".into()),
        ..ChatOpts::default()
    };
    let reply = chat(ep, &[ChatMsg::user("Trả lời đúng một từ: OK")], opts).await?;
    Ok(LlmTestReport {
        host: endpoint_host(ep),
        model: if reply.model.is_empty() {
            ep.model.clone()
        } else {
            reply.model
        },
        latency_ms: started.elapsed().as_millis(),
    })
}

/// One OpenAI-compatible `/chat/completions` call (async core).
///
/// # Errors
/// Returns the [`LlmError`] of [`chat`] as an `anyhow::Error`.
pub async fn chat_completions(
    ep: &LlmEndpoint,
    system: &str,
    user: &str,
) -> anyhow::Result<String> {
    let reply = chat(
        ep,
        &[ChatMsg::system(system), ChatMsg::user(user)],
        ChatOpts::default(),
    )
    .await?;
    Ok(reply.content)
}

/// Blocking wrapper for the sync `LlmProvider` trait. Must be called
/// outside an async runtime (GUI/TUI worker threads).
pub fn chat_completions_blocking(
    ep: &LlmEndpoint,
    system: &str,
    user: &str,
) -> anyhow::Result<String> {
    if tokio::runtime::Handle::try_current().is_ok() {
        anyhow::bail!(
            "chat_completions_blocking gọi trong async runtime — dùng chat_completions().await"
        );
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(chat_completions(ep, system, user))
}

/// Discover models live from a server: OpenAI `GET /models` first,
/// Ollama-native `/api/tags` fallback (same host, strip trailing `/v1`).
pub async fn fetch_models(base_url: &str, api_key: &str) -> Vec<String> {
    let base = base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Vec::new();
    }
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
    {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let get = |url: String| {
        let mut r = client.get(url);
        if !api_key.trim().is_empty() {
            if is_google_native_endpoint(base) {
                r = r.header("x-goog-api-key", api_key.trim());
            } else {
                r = r.bearer_auth(api_key.trim());
            }
        }
        r
    };
    if is_google_native_endpoint(base) {
        let root = google_api_root(base);
        if let Ok(resp) = get(format!("{root}/models?pageSize=100")).send().await {
            if resp.status().is_success() {
                if let Ok(v) = resp.json::<serde_json::Value>().await {
                    let mut ids: Vec<String> = v
                        .get("models")
                        .and_then(|d| d.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|m| {
                                    m.get("name")
                                        .and_then(|i| i.as_str())
                                        .map(|s| s.strip_prefix("models/").unwrap_or(s).to_string())
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    ids.sort();
                    ids.dedup();
                    return ids;
                }
            }
        }
        return Vec::new();
    }
    if let Ok(resp) = get(format!("{base}/models")).send().await {
        if resp.status().is_success() {
            if let Ok(v) = resp.json::<serde_json::Value>().await {
                let mut ids: Vec<String> = v
                    .get("data")
                    .and_then(|d| d.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|m| {
                                m.get("id").and_then(|i| i.as_str()).map(str::to_string)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                ids.sort();
                ids.dedup();
                if !ids.is_empty() {
                    return ids;
                }
            }
        }
    }
    let host = base.strip_suffix("/v1").unwrap_or(base);
    if let Ok(resp) = get(format!("{host}/api/tags")).send().await {
        if resp.status().is_success() {
            if let Ok(v) = resp.json::<serde_json::Value>().await {
                let mut ids: Vec<String> = v
                    .get("models")
                    .and_then(|d| d.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|m| {
                                m.get("name").and_then(|i| i.as_str()).map(str::to_string)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                ids.sort();
                ids.dedup();
                return ids;
            }
        }
    }
    Vec::new()
}

/// OpenCode Go subscription, OpenAI-compatible chat endpoint (from `GET /inference/go/v1/models`,
/// 2026-12-01). DeepSeek models there are zero-retention and never trained on.
pub const OPENCODE_GO_BASE_URL: &str = "https://opencode.ai/inference/go/openai/v1";

/// Default model for the OpenCode Go preset.
pub const OPENCODE_GO_DEFAULT_MODEL: &str = "deepseek-v4.1-flash";

/// Google Generative Language API base URL (used for Gemma 4 and Gemini models).
pub const GOOGLE_GEMINI_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";

/// Default Gemma 4 model on Google Generative Language API.
pub const GOOGLE_GEMMA_DEFAULT_MODEL: &str = "gemma-4-26b-a4b-it";

/// Default Gemini Flash alias on Google Generative Language API.
pub const GOOGLE_GEMINI_DEFAULT_MODEL: &str = "gemini-flash-latest";

/// Known OpenAI-compatible vendors (baseURL + env key + starter models).
/// omp users paste these into opencode.json; zlite reads them from there.
/// Registry here is only a shortcut for `/model add` and GUI hints.
pub struct VendorDef {
    pub name: &'static str,
    pub base_url: &'static str,
    pub env_key: &'static str,
    pub models: &'static [&'static str],
}

pub const VENDOR_REGISTRY: &[VendorDef] = &[
    VendorDef {
        name: "ollama",
        base_url: "http://127.0.0.1:11434/v1",
        env_key: "",
        models: &["llama3.1", "qwen2.5:7b"],
    },
    VendorDef {
        name: "opencode-go",
        base_url: OPENCODE_GO_BASE_URL,
        env_key: "OPENCODE_API_KEY",
        models: &["deepseek-v4.1-flash", "deepseek-v4-pro"],
    },
    VendorDef {
        name: "deepseek",
        base_url: "https://api.deepseek.com/v1",
        env_key: "DEEPSEEK_API_KEY",
        models: &["deepseek-chat", "deepseek-reasoner"],
    },
    VendorDef {
        name: "minimax",
        base_url: "https://api.minimax.io/v1",
        env_key: "MINIMAX_API_KEY",
        models: &["MiniMax-M2.1", "MiniMax-M2"],
    },
    VendorDef {
        name: "openai",
        base_url: "https://api.openai.com/v1",
        env_key: "OPENAI_API_KEY",
        models: &["gpt-5.2", "gpt-4.1"],
    },
    VendorDef {
        name: "anthropic",
        base_url: "https://api.anthropic.com/v1",
        env_key: "ANTHROPIC_API_KEY",
        models: &["claude-opus-4-6", "claude-sonnet-4-5"],
    },
    VendorDef {
        name: "google",
        base_url: GOOGLE_GEMINI_BASE_URL,
        env_key: "GOOGLE_API_KEY",
        models: &[
            "gemma-4-26b-a4b-it",
            "gemma-4-31b-it",
            "gemini-flash-latest",
            "gemini-2.5-flash",
        ],
    },
    VendorDef {
        name: "qwen",
        base_url: "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
        env_key: "QWEN_API_KEY",
        models: &["qwen-max", "qwen-plus"],
    },
    VendorDef {
        name: "moonshot",
        base_url: "https://api.moonshot.ai/v1",
        env_key: "MOONSHOT_API_KEY",
        models: &["kimi-k2", "kimi-k2-thinking"],
    },
    VendorDef {
        name: "zhipu",
        base_url: "https://open.bigmodel.cn/api/paas/v4",
        env_key: "ZHIPU_API_KEY",
        models: &["glm-4.6", "glm-4.5"],
    },
    VendorDef {
        name: "groq",
        base_url: "https://api.groq.com/openai/v1",
        env_key: "GROQ_API_KEY",
        models: &["llama-3.3-70b-versatile", "moonshotai/kimi-k2-instruct"],
    },
    VendorDef {
        name: "together",
        base_url: "https://api.together.xyz/v1",
        env_key: "TOGETHER_API_KEY",
        models: &[
            "meta-llama/Llama-4-Maverick-17B-128E-Instruct-FP8",
            "Qwen/Qwen3-235B-A22B-fp8",
        ],
    },
    VendorDef {
        name: "fireworks",
        base_url: "https://api.fireworks.ai/inference/v1",
        env_key: "FIREWORKS_API_KEY",
        models: &[
            "accounts/fireworks/models/kimi-k2-instruct",
            "accounts/fireworks/models/glm-4-6",
        ],
    },
    VendorDef {
        name: "deepinfra",
        base_url: "https://api.deepinfra.com/v1/openai",
        env_key: "DEEPINFRA_API_TOKEN",
        models: &["Qwen/Qwen3-235B-A22B", "moonshotai/Kimi-K2-Instruct"],
    },
    VendorDef {
        name: "openrouter",
        base_url: "https://openrouter.ai/api/v1",
        env_key: "OPENROUTER_API_KEY",
        models: &["qwen/qwen3-max", "moonshotai/kimi-k2"],
    },
    VendorDef {
        name: "cerebras",
        base_url: "https://api.cerebras.ai/v1",
        env_key: "CEREBRAS_API_KEY",
        models: &["llama-3.3-70b", "qwen-3-32b"],
    },
    VendorDef {
        name: "novita",
        base_url: "https://api.novita.ai/openai/v1",
        env_key: "NOVITA_API_KEY",
        models: &["qwen/qwen3-max", "moonshotai/kimi-k2-instruct"],
    },
    VendorDef {
        name: "siliconflow",
        base_url: "https://api.siliconflow.com/v1",
        env_key: "SILICONFLOW_API_KEY",
        models: &["Qwen/Qwen3-235B-A22B", "moonshotai/Kimi-K2-Instruct"],
    },
    VendorDef {
        name: "xai",
        base_url: "https://api.x.ai/v1",
        env_key: "XAI_API_KEY",
        models: &["grok-4", "grok-3-mini"],
    },
    VendorDef {
        name: "mistral",
        base_url: "https://api.mistral.ai/v1",
        env_key: "MISTRAL_API_KEY",
        models: &["mistral-large-latest", "mistral-medium-latest"],
    },
    VendorDef {
        name: "volcengine",
        base_url: "https://ark.cn-beijing.volces.com/api/v3",
        env_key: "VOLCENGINE_API_KEY",
        models: &["doubao-seed-1-6", "doubao-seed-1-6-thinking"],
    },
    VendorDef {
        name: "stepfun",
        base_url: "https://api.stepfun.com/v1",
        env_key: "STEPFUN_API_KEY",
        models: &["step-3", "step-2-mini"],
    },
    VendorDef {
        name: "baidu",
        base_url: "https://qianfan.baidubce.com/v2",
        env_key: "BAIDU_API_KEY",
        models: &["ernie-4.5-turbo", "ernie-x1-turbo"],
    },
    VendorDef {
        name: "tencent",
        base_url: "https://api.hunyuan.cloud.tencent.com/v1",
        env_key: "TENCENT_API_KEY",
        models: &["hunyuan-turbos-latest", "hunyuan-t1-latest"],
    },
    VendorDef {
        name: "iflytek",
        base_url: "https://spark-api.open.xf-yun.com/v1",
        env_key: "IFLYTEK_API_KEY",
        models: &["spark-4.0-ultra", "spark-x1"],
    },
    VendorDef {
        name: "internlm",
        base_url: "https://internlm-chat.intern-ai.org.cn/api/v1",
        env_key: "INTERNLM_API_KEY",
        models: &["internlm3-latest"],
    },
];

/// Look up a vendor by name (case-insensitive).
pub fn vendor_def(name: &str) -> Option<&'static VendorDef> {
    VENDOR_REGISTRY
        .iter()
        .find(|v| v.name.eq_ignore_ascii_case(name.trim()))
}

/// All selectable models: opencode.json first, then vendor starters.
/// Returns (display `provider/id`, base_url, id). No hardcoded-only list:
/// opencode.json always wins on conflict.
pub fn list_models() -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    if let Some(path) = opencode_config_path() {
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<OpencodeConfig>(&text) {
                let mut provs: Vec<(&String, &OpencodeProvider)> = cfg.provider.iter().collect();
                provs.sort_by_key(|(n, _)| n.as_str());
                for (prov, p) in provs {
                    let url = p.options.base_url.trim().trim_end_matches('/').to_string();
                    if url.is_empty() {
                        continue;
                    }
                    let mut ids: Vec<&String> = p.models.keys().collect();
                    ids.sort();
                    for id in ids {
                        out.push((format!("{prov}/{id}"), url.clone(), id.clone()));
                    }
                }
            }
        }
    }
    for v in VENDOR_REGISTRY {
        for m in v.models {
            let disp = format!("{}/{}", v.name, m);
            if !out.iter().any(|(d, _, _)| d == &disp) {
                out.push((disp, v.base_url.to_string(), m.to_string()));
            }
        }
    }
    out
}

/// Env key convention for a provider.
pub fn env_key_for_provider(prov: &str) -> Option<String> {
    let p = prov.trim();
    if p.is_empty() || p == "ollama" {
        return None;
    }
    if let Some(v) = vendor_def(p) {
        return Some(v.env_key.to_string());
    }
    Some(format!("{}_API_KEY", p.to_uppercase().replace('-', "_")))
}

/// Sync model info from opencode config: returns (provider/model, base_url).
pub fn opencode_model_info() -> Option<(String, String)> {
    let path = opencode_config_path()?;
    let text = std::fs::read_to_string(&path).ok()?;
    let cfg: OpencodeConfig = serde_json::from_str(&text).ok()?;
    let (prov, id) = parse_opencode_model(&cfg.model)?;
    let url = cfg.provider.get(&prov)?.options.base_url.clone();
    if url.is_empty() {
        return None;
    }
    Some((
        format!("{prov}/{id}"),
        url.trim_end_matches('/').to_string(),
    ))
}

/// Provider glue: builds prompts from [`crate::group_llm::GroupContext`]
/// and answers through the resolved endpoint.
pub struct UnifiedProvider {
    pub ep: LlmEndpoint,
}

impl UnifiedProvider {
    /// Resolve from settings triple (empty strings = unset → fall through).
    /// Key order: env → OS keychain → settings field.
    pub fn from_settings(base_url: &str, api_key: &str, model: &str) -> Self {
        let env_url = llm_env("BASE_URL").unwrap_or_default();
        let env_model = llm_env("MODEL").unwrap_or_default();
        let url = if !env_url.trim().is_empty() {
            env_url
        } else {
            base_url.trim().to_string()
        };
        let model_v = if !env_model.trim().is_empty() {
            env_model
        } else {
            model.trim().to_string()
        };
        let (key, _) = crate::auth::resolve_key(api_key);
        let ep = resolve_endpoint((&url, &key, &model_v));
        Self { ep }
    }

    /// Resolve from `app_settings.json` in the data folder (GUI-saved Base URL and model).
    pub fn from_app_settings() -> Self {
        let settings = std::fs::read_to_string("app_settings.json")
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .unwrap_or_default();
        let field = |k: &str| {
            settings
                .get(k)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        };
        Self::from_settings(
            &field("llm_base_url"),
            &field("llm_api_key"),
            &field("llm_model"),
        )
    }

    /// Direct constructor (session override, key already resolved).
    pub fn from_parts(base_url: &str, api_key: &str, model: &str, source: &str) -> Self {
        Self {
            ep: resolve_endpoint((base_url, api_key, model)).with_source(source),
        }
    }

    pub fn sys_and_user(
        &self,
        ctx: &crate::group_llm::GroupContext,
        q: Option<&str>,
    ) -> (String, String) {
        let system =
            "Bạn là trợ lý tóm tắt và hỏi đáp hội thoại Zalo. Trả lời ngắn gọn, tiếng Việt."
                .to_string();
        let mut u = format!(
            "Hội thoại: {}\nGhi chú: {}\nThống kê: {}\n",
            ctx.thread_name, ctx.note, ctx.stats_summary
        );
        for m in ctx.recent_messages.iter().rev().take(15) {
            u.push_str(&format!("- {}: {}\n", m.sender, m.text));
        }
        if let Some(q) = q {
            u.push_str(&format!("\nCâu hỏi: {q}"));
        } else {
            u.push_str("\nTóm tắt hội thoại trên trong 5-8 dòng, nêu việc cần theo dõi.");
        }
        (system, u)
    }
}

impl crate::group_llm::LlmProvider for UnifiedProvider {
    fn summarize(&self, ctx: &crate::group_llm::GroupContext) -> anyhow::Result<String> {
        let (s, u) = self.sys_and_user(ctx, None);
        chat_completions_blocking(&self.ep, &s, &u)
    }

    fn ask(&self, ctx: &crate::group_llm::GroupContext, question: &str) -> anyhow::Result<String> {
        let (s, u) = self.sys_and_user(ctx, Some(question));
        chat_completions_blocking(&self.ep, &s, &u)
    }
}
