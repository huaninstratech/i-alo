use std::io::{Read, Write};
use std::net::TcpListener;

use zalo_rust::llm::{
    build_google_request_body, chat, classify_status, endpoint_host, google_generate_url,
    is_gemma_model, is_google_native_endpoint, is_local_or_private_host, llm_env, parse_chat_reply,
    parse_google_reply, resolve_endpoint_strict, test_connection, ChatMsg, ChatOpts, LlmEndpoint,
    LlmError, GOOGLE_GEMINI_BASE_URL, GOOGLE_GEMMA_DEFAULT_MODEL,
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

#[test]
fn google_endpoint_and_gemma_model_detection() {
    assert!(is_google_native_endpoint(GOOGLE_GEMINI_BASE_URL));
    assert!(is_google_native_endpoint(
        "https://generativelanguage.googleapis.com/v1beta/models/gemini-flash-latest:generateContent"
    ));
    assert!(!is_google_native_endpoint(
        "https://generativelanguage.googleapis.com/v1beta/openai"
    ));
    assert!(!is_google_native_endpoint("https://api.deepseek.com/v1"));

    assert!(is_gemma_model(GOOGLE_GEMMA_DEFAULT_MODEL));
    assert!(is_gemma_model("models/gemma-4-31b-it"));
    assert!(!is_gemma_model("gemini-flash-latest"));
}

#[test]
fn local_and_private_host_classification() {
    assert!(is_local_or_private_host("localhost"));
    assert!(is_local_or_private_host("127.0.0.1"));
    assert!(is_local_or_private_host("::1"));
    assert!(is_local_or_private_host("100.64.0.10"));
    assert!(is_local_or_private_host("192.168.1.25"));
    assert!(is_local_or_private_host("10.0.0.5"));
    assert!(!is_local_or_private_host(
        "generativelanguage.googleapis.com"
    ));
    assert!(!is_local_or_private_host("api.openai.com"));
}

#[test]
fn google_reply_parser_skips_thought_parts_and_counts_tokens() {
    let body = serde_json::json!({
        "modelVersion": "gemma-4-26b-a4b-it",
        "candidates": [{
            "finishReason": "STOP",
            "content": {
                "role": "model",
                "parts": [
                    {"thought": true, "text": "Thinking step..."},
                    {"text": "{\"ok\": true}"}
                ]
            }
        }],
        "usageMetadata": {
            "promptTokenCount": 42,
            "candidatesTokenCount": 6,
            "thoughtsTokenCount": 14
        }
    });
    let reply = parse_google_reply(&body, "gemma-4-26b-a4b-it").unwrap();
    assert_eq!(reply.content, "{\"ok\": true}");
    assert_eq!(reply.model, "gemma-4-26b-a4b-it");
    assert_eq!(reply.prompt_tokens, Some(42));
    assert_eq!(reply.completion_tokens, Some(20));
    assert_eq!(reply.finish_reason.as_deref(), Some("stop"));
    assert!(!reply.ran_out_of_tokens());
}

#[test]
fn google_reply_parser_flags_max_tokens_when_only_thoughts_returned() {
    let body = serde_json::json!({
        "candidates": [{
            "finishReason": "MAX_TOKENS",
            "content": {
                "role": "model",
                "parts": [{"thought": true, "text": "Thinking..."}]
            }
        }]
    });
    let reply = parse_google_reply(&body, "gemma-4-26b-a4b-it").unwrap();
    assert_eq!(reply.content, "");
    assert_eq!(reply.finish_reason.as_deref(), Some("length"));
    assert!(reply.ran_out_of_tokens());
}

#[test]
fn openai_compat_supports_array_content_and_null_on_length() {
    let arr_body = serde_json::json!({
        "model": "gpt-test",
        "choices": [{
            "finish_reason": "stop",
            "message": {"content": [{"type": "text", "text": "Xin "}, {"type": "text", "text": "chào"}]}
        }]
    });
    let reply = parse_chat_reply(&arr_body).unwrap();
    assert_eq!(reply.content, "Xin chào");

    let null_len = serde_json::json!({
        "model": "deepseek-reasoner",
        "choices": [{
            "finish_reason": "length",
            "message": {"content": null}
        }]
    });
    let len_reply = parse_chat_reply(&null_len).unwrap();
    assert_eq!(len_reply.content, "");
    assert!(len_reply.ran_out_of_tokens());
}

#[test]
fn google_request_builder_handles_gemini_and_gemma_differently() {
    assert_eq!(
        google_generate_url(GOOGLE_GEMINI_BASE_URL, "gemma-4-26b-a4b-it"),
        "https://generativelanguage.googleapis.com/v1beta/models/gemma-4-26b-a4b-it:generateContent"
    );
    assert_eq!(
        google_generate_url(
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-flash-latest:generateContent",
            "models/gemma-4-31b-it"
        ),
        "https://generativelanguage.googleapis.com/v1beta/models/gemma-4-31b-it:generateContent"
    );

    let msgs = [
        ChatMsg::system("SYSTEM_RULE"),
        ChatMsg::user("USER_MSG"),
        ChatMsg::assistant("MODEL_MSG"),
    ];
    let opts = ChatOpts {
        json_mode: true,
        max_tokens: Some(1024),
        temperature: Some(0.1),
        ..ChatOpts::default()
    };

    let gemma_body = build_google_request_body("gemma-4-26b-a4b-it", &msgs, &opts);
    assert!(gemma_body.get("systemInstruction").is_none());
    assert!(gemma_body["generationConfig"]
        .get("responseMimeType")
        .is_none());
    let first_text = gemma_body["contents"][0]["parts"][0]["text"]
        .as_str()
        .unwrap();
    assert!(first_text.contains("SYSTEM_RULE"));
    assert!(first_text.contains("USER_MSG"));
    assert_eq!(gemma_body["contents"][1]["role"], "model");

    let gemini_body = build_google_request_body("gemini-flash-latest", &msgs, &opts);
    assert_eq!(
        gemini_body["systemInstruction"]["parts"][0]["text"],
        "SYSTEM_RULE"
    );
    assert_eq!(
        gemini_body["generationConfig"]["responseMimeType"],
        "application/json"
    );
    assert_eq!(gemini_body["contents"][0]["parts"][0]["text"], "USER_MSG");
}
