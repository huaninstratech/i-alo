use std::io::{Read, Write};
use std::net::TcpListener;

use zalo_rust::llm::{
    chat, classify_status, endpoint_host, llm_env, parse_chat_reply, resolve_endpoint_strict,
    test_connection, ChatMsg, ChatOpts, LlmEndpoint, LlmError,
};

fn env_overrides_present() -> bool {
    [
        "I_ALO_LLM_BASE_URL",
        "I_ALO_LLM_MODEL",
        "CTDOZ_BASE_URL",
        "CTDOZ_MODEL",
    ]
    .iter()
    .any(|k| std::env::var(k).is_ok_and(|v| !v.trim().is_empty()))
}

/// Serve exactly one HTTP response on localhost and hand back the raw request text.
fn one_shot_server(
    status_line: &'static str,
    extra_headers: &'static str,
    body: &'static str,
) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = sock.read(&mut chunk).unwrap();
            buf.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&buf).to_string();
            if let Some(head_end) = text.find("\r\n\r\n") {
                let len = text[..head_end]
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if buf.len() >= head_end + 4 + len || n == 0 {
                    break;
                }
            }
            if n == 0 {
                break;
            }
        }
        let response = format!(
            "{status_line}\r\n{extra_headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        sock.write_all(response.as_bytes()).unwrap();
        String::from_utf8_lossy(&buf).to_string()
    });
    (base, handle)
}

fn endpoint(base_url: &str) -> LlmEndpoint {
    LlmEndpoint {
        base_url: base_url.to_string(),
        api_key: "sk-test".to_string(),
        model: "deepseek-chat".to_string(),
        source: "settings".to_string(),
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn strict_resolver_requires_http_url_and_model() {
    if env_overrides_present() {
        return;
    }
    assert!(resolve_endpoint_strict("", "k", "m").is_none());
    assert!(resolve_endpoint_strict("https://api.deepseek.com/v1", "k", " ").is_none());
    assert!(resolve_endpoint_strict("ftp://x/v1", "k", "m").is_none());
    let ep = resolve_endpoint_strict(" https://api.deepseek.com/v1/ ", " k ", " deepseek-chat ")
        .unwrap();
    assert_eq!(ep.base_url, "https://api.deepseek.com/v1");
    assert_eq!(ep.api_key, "k");
    assert_eq!(ep.model, "deepseek-chat");
    assert_eq!(ep.source, "settings");
    assert_eq!(endpoint_host(&ep), "api.deepseek.com");
}

#[test]
fn statuses_map_to_retry_categories() {
    assert_eq!(classify_status(401, None), LlmError::Auth(401));
    assert_eq!(
        classify_status(429, Some(" 7 ")),
        LlmError::RateLimit {
            retry_after_secs: Some(7)
        }
    );
    assert_eq!(classify_status(503, None), LlmError::Server(503));
    assert_eq!(classify_status(400, None), LlmError::BadRequest(400));
    assert!(classify_status(503, None).is_transient());
    assert!(!classify_status(401, None).is_transient());
}

#[test]
fn reply_parser_reads_content_model_and_usage() {
    let body = serde_json::json!({
        "model": "deepseek-chat",
        "choices": [{"message": {"role": "assistant", "content": "OK"}}],
        "usage": {"prompt_tokens": 12, "completion_tokens": 1}
    });
    let reply = parse_chat_reply(&body).unwrap();
    assert_eq!(reply.content, "OK");
    assert_eq!(reply.model, "deepseek-chat");
    assert_eq!(
        (reply.prompt_tokens, reply.completion_tokens),
        (Some(12), Some(1))
    );
    assert!(matches!(
        parse_chat_reply(&serde_json::json!({"choices": []})),
        Err(LlmError::InvalidResponse(_))
    ));
    assert!(!reply.ran_out_of_tokens());
}

#[test]
fn reply_parser_flags_a_reasoning_model_that_ran_out_of_tokens() {
    let body = serde_json::json!({
        "model": "deepseek-v4.1-flash",
        "choices": [{
            "finish_reason": "length",
            "message": {"role": "assistant", "content": "", "reasoning_content": "We need..."}
        }],
        "usage": {"prompt_tokens": 799, "completion_tokens": 2000}
    });
    let reply = parse_chat_reply(&body).unwrap();
    assert_eq!(reply.finish_reason.as_deref(), Some("length"));
    assert!(reply.ran_out_of_tokens());
}

#[test]
fn chat_sends_bearer_key_and_json_mode() {
    let (base, server) = one_shot_server(
        "HTTP/1.1 200 OK",
        "",
        r#"{"model":"deepseek-chat","choices":[{"message":{"content":"{\"ok\":true}"}}]}"#,
    );
    let opts = ChatOpts {
        json_mode: true,
        max_tokens: Some(50),
        temperature: Some(0.0),
        session_id: Some("thread-abc".into()),
        ..ChatOpts::default()
    };
    let reply = runtime()
        .block_on(chat(&endpoint(&base), &[ChatMsg::user("xin chào")], opts))
        .unwrap();
    assert_eq!(reply.content, r#"{"ok":true}"#);
    let request = server.join().unwrap();
    let lower = request.to_ascii_lowercase();
    assert!(request.starts_with("POST /v1/chat/completions "));
    assert!(lower.contains("authorization: bearer sk-test"));
    assert!(lower.contains("x-opencode-session: thread-abc"));
    assert!(lower.contains("user-agent: i-alo/"));
    assert!(request.contains(r#""response_format":{"type":"json_object"}"#));
    assert!(request.contains(r#""max_tokens":50"#));
}

#[test]
fn opencode_go_preset_points_at_the_go_chat_endpoint() {
    let ep = LlmEndpoint {
        base_url: zalo_rust::llm::OPENCODE_GO_BASE_URL.to_string(),
        model: zalo_rust::llm::OPENCODE_GO_DEFAULT_MODEL.to_string(),
        ..LlmEndpoint::default()
    };
    assert_eq!(endpoint_host(&ep), "opencode.ai");
    assert!(ep.base_url.ends_with("/inference/go/openai/v1"));
    assert_eq!(ep.model, "deepseek-v4.1-flash");
}

#[test]
fn error_text_never_echoes_the_response_body() {
    let (base, server) = one_shot_server(
        "HTTP/1.1 400 Bad Request",
        "",
        r#"{"error":"ECHOED-PROMPT-AND-KEY"}"#,
    );
    let err = runtime()
        .block_on(chat(
            &endpoint(&base),
            &[ChatMsg::user("bí mật")],
            ChatOpts::default(),
        ))
        .unwrap_err();
    server.join().unwrap();
    assert_eq!(err, LlmError::BadRequest(400));
    assert!(!err.to_string().contains("ECHOED"));
}

#[test]
fn rate_limit_carries_retry_after() {
    let (base, server) = one_shot_server(
        "HTTP/1.1 429 Too Many Requests",
        "Retry-After: 30\r\n",
        "{}",
    );
    let err = runtime()
        .block_on(chat(
            &endpoint(&base),
            &[ChatMsg::user("x")],
            ChatOpts::default(),
        ))
        .unwrap_err();
    server.join().unwrap();
    assert_eq!(
        err,
        LlmError::RateLimit {
            retry_after_secs: Some(30)
        }
    );
}

#[test]
fn connection_test_reports_host_and_model() {
    let (base, server) = one_shot_server(
        "HTTP/1.1 200 OK",
        "",
        r#"{"model":"deepseek-chat-v3","choices":[{"message":{"content":"OK"}}]}"#,
    );
    let report = runtime()
        .block_on(test_connection(&endpoint(&base)))
        .unwrap();
    server.join().unwrap();
    assert_eq!(report.host, "127.0.0.1");
    assert_eq!(report.model, "deepseek-chat-v3");
}

#[test]
fn unconfigured_endpoint_fails_without_network() {
    let err = runtime()
        .block_on(chat(
            &LlmEndpoint::default(),
            &[ChatMsg::user("x")],
            ChatOpts::default(),
        ))
        .unwrap_err();
    assert_eq!(err, LlmError::NotConfigured);
}

#[test]
fn llm_env_prefers_the_i_alo_name_and_falls_back_to_the_old_one() {
    // A probe name no other test reads, so setting it cannot race them.
    let (current, legacy) = ("I_ALO_LLM_ENV_PROBE", "CTDOZ_ENV_PROBE");
    std::env::remove_var(current);
    std::env::set_var(legacy, "legacy");
    assert_eq!(llm_env("ENV_PROBE").as_deref(), Some("legacy"));
    std::env::set_var(current, "  ");
    assert_eq!(
        llm_env("ENV_PROBE").as_deref(),
        Some("legacy"),
        "a blank value counts as unset"
    );
    std::env::set_var(current, "current");
    assert_eq!(llm_env("ENV_PROBE").as_deref(), Some("current"));
    std::env::remove_var(current);
    std::env::remove_var(legacy);
    assert_eq!(llm_env("ENV_PROBE"), None);
}
