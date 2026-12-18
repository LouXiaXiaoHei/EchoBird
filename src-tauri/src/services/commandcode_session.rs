//! Command Code 的会话 ID 头兼容。
//!
//! 官方 Provider API 自 2026-12-23 起要求 GOAT / Pro / Max 请求携带
//! `CommandCode-Session-Id`（或它接受的若干客户端会话头）。EchoBird 的
//! 各条代理链路在转发时不能丢失这个身份：优先透传入站请求已有的会话头，
//! 否则把同一个对话的信号稳定映射成一个会话 ID。

use axum::http::{HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// 官方给任意客户端/SDK 使用的规范头名（HeaderMap 统一小写）。
pub(crate) const HEADER_NAME: &str = "commandcode-session-id";

/// 官方文档列出的兼容头，顺序即优先级。
const INBOUND_HEADERS: &[&str] = &[
    HEADER_NAME,
    "x-claude-code-session-id",
    "session-id",
    "session_id",
    "x-session-affinity",
    "x-deepseek-harness-session-id",
    "agent-session-id",
    "x-session-id",
    // EchoBird 其他链路已经识别的会话头，一并沿用。
    "x-opencode-session",
    "x-opencode-session-id",
    "conversation-id",
];

/// 转发到本机其他代理时保留客户端传入的会话头。
pub(crate) fn forwarded_headers(inbound: &HeaderMap) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for name in INBOUND_HEADERS {
        if let Some(value) = inbound.get(*name) {
            headers.insert(HeaderName::from_static(name), value.clone());
        }
    }
    headers
}

pub(crate) fn is_commandcode_url(url: &str) -> bool {
    url::Url::parse(url).ok().is_some_and(|url| {
        let host = url.host_str().unwrap_or_default();
        host == "commandcode.ai" || host.ends_with(".commandcode.ai")
    })
}

pub(crate) fn session_id(inbound: Option<&HeaderMap>, body: &Value) -> String {
    if let Some(value) = inbound.and_then(inbound_session) {
        return value;
    }
    if let Some(value) = body_session(body) {
        return value;
    }
    match conversation_signal(body) {
        Some(signal) => derived_session_id(&signal),
        None => Uuid::new_v4().to_string(),
    }
}

/// 向 `HeaderMap` 追加 `CommandCode-Session-Id`，仅对 CommandCode 模型 URL 生效。
pub(crate) fn apply_to_headers(
    headers: &mut HeaderMap,
    inbound: Option<&HeaderMap>,
    body: &Value,
    url: &str,
) {
    if !is_commandcode_url(url) {
        return;
    }
    if let Ok(value) = HeaderValue::from_str(&session_id(inbound, body)) {
        headers.insert(HEADER_NAME, value);
    }
}

/// 向 `RequestBuilder` 追加 `CommandCode-Session-Id`，仅对 CommandCode 模型 URL 生效。
pub(crate) fn apply_request(
    request: reqwest::RequestBuilder,
    inbound: Option<&HeaderMap>,
    body: &Value,
    url: &str,
) -> reqwest::RequestBuilder {
    if !is_commandcode_url(url) {
        return request;
    }
    match HeaderValue::from_str(&session_id(inbound, body)) {
        Ok(value) => request.header(HEADER_NAME, value),
        Err(_) => request,
    }
}

fn inbound_session(headers: &HeaderMap) -> Option<String> {
    INBOUND_HEADERS.iter().find_map(|name| {
        headers
            .get(*name)
            .and_then(|value| value.to_str().ok())
            .filter(|value| valid_session(value))
            .map(str::to_owned)
    })
}

fn body_session(body: &Value) -> Option<String> {
    [
        body["metadata"]["session_id"].as_str(),
        body["session_id"].as_str(),
        body["metadata"]["conversation_id"].as_str(),
        body["conversation_id"].as_str(),
    ]
    .into_iter()
    .flatten()
    .find(|value| valid_session(value))
    .map(str::to_owned)
}

fn conversation_signal(body: &Value) -> Option<String> {
    body["messages"]
        .as_array()
        .and_then(|messages| first_user_message(messages))
        .or_else(|| body.get("input").and_then(input_signal))
        .or_else(|| {
            body["prompt_cache_key"]
                .as_str()
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        })
}

fn first_user_message(messages: &[Value]) -> Option<String> {
    messages
        .iter()
        .find(|message| message["role"] == "user")
        .map(|message| content_signal(&message["content"]))
}

fn input_signal(input: &Value) -> Option<String> {
    match input {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Array(items) => items
            .iter()
            .find_map(|item| (item["role"] == "user").then(|| content_signal(&item["content"]))),
        _ => None,
    }
}

fn content_signal(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => {
            let text = parts
                .iter()
                .filter_map(|part| part["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if text.is_empty() {
                content.to_string()
            } else {
                text
            }
        }
        _ => content.to_string(),
    }
}

fn derived_session_id(signal: &str) -> String {
    let digest = Sha256::digest(format!("commandcode\0{signal}").as_bytes());
    format!("echobird-{digest:x}")
}

/// 官方文档：任意可打印 ASCII 字符串，最长 256 个字符。
fn valid_session(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn header(name: &'static str, value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(name, HeaderValue::from_str(value).unwrap());
        headers
    }

    #[test]
    fn forwards_recognized_session_headers_only() {
        let mut headers = HeaderMap::new();
        headers.insert(HEADER_NAME, HeaderValue::from_static("session"));
        headers.insert("x-session-id", HeaderValue::from_static("fallback"));
        headers.insert("authorization", HeaderValue::from_static("Bearer secret"));
        let forwarded = forwarded_headers(&headers);
        assert_eq!(forwarded.get(HEADER_NAME).unwrap(), "session");
        assert_eq!(forwarded.get("x-session-id").unwrap(), "fallback");
        assert!(forwarded.get("authorization").is_none());
    }

    #[test]
    fn recognizes_only_commandcode_urls() {
        assert!(is_commandcode_url(
            "https://api.commandcode.ai/provider/v1/chat/completions"
        ));
        assert!(is_commandcode_url(
            "https://api.commandcode.ai/provider/v1/messages"
        ));
        assert!(is_commandcode_url(
            "https://api.commandcode.ai/provider/v1/messages?x=1"
        ));
        assert!(is_commandcode_url("https://commandcode.ai/provider/v1"));
        assert!(!is_commandcode_url(
            "https://api.opencode.ai/zen/go/v1/messages"
        ));
        assert!(!is_commandcode_url("https://example.com/providers/v1"));
    }

    #[test]
    fn prefers_canonical_header_then_documented_fallbacks() {
        let body = json!({"messages":[{"role":"user","content":"hello"}]});

        let headers = header("commandcode-session-id", "canonical");
        assert_eq!(session_id(Some(&headers), &body), "canonical");

        let headers = header("x-claude-code-session-id", "claude");
        assert_eq!(session_id(Some(&headers), &body), "claude");

        let headers = header("session-id", "codex");
        assert_eq!(session_id(Some(&headers), &body), "codex");

        let headers = header("session_id", "codex-legacy");
        assert_eq!(session_id(Some(&headers), &body), "codex-legacy");

        let headers = header("x-session-affinity", "pi");
        assert_eq!(session_id(Some(&headers), &body), "pi");

        let headers = header("x-deepseek-harness-session-id", "harness");
        assert_eq!(session_id(Some(&headers), &body), "harness");

        let headers = header("agent-session-id", "goose");
        assert_eq!(session_id(Some(&headers), &body), "goose");

        let headers = header("x-session-id", "opencode");
        assert_eq!(session_id(Some(&headers), &body), "opencode");

        let mut headers = header("x-session-id", "fallback");
        headers.insert(HEADER_NAME, HeaderValue::from_static("canonical"));
        assert_eq!(session_id(Some(&headers), &body), "canonical");
    }

    #[test]
    fn ignores_invalid_inbound_ids() {
        let body = json!({"messages":[{"role":"user","content":"hello"}]});
        let headers = header("x-session-id", &"a".repeat(257));
        let from_header = session_id(Some(&headers), &body);
        assert_ne!(from_header, "a".repeat(257));
        assert_eq!(from_header, session_id(None, &body));

        let headers = header("x-session-id", "");
        let from_header = session_id(Some(&headers), &body);
        assert_eq!(from_header, session_id(None, &body));
    }

    #[test]
    fn uses_body_session_before_conversation_seed() {
        let body = json!({
            "metadata":{"session_id":"meta-session"},
            "messages":[{"role":"user","content":"hello"}]
        });
        assert_eq!(session_id(None, &body), "meta-session");

        let body = json!({"session_id":"top-session","input":"hello"});
        assert_eq!(session_id(None, &body), "top-session");
    }

    #[test]
    fn derives_stable_id_from_the_first_user_turn() {
        let first = json!({"messages":[
            {"role":"system","content":"rules"},
            {"role":"user","content":"first"}
        ]});
        let later = json!({"messages":[
            {"role":"system","content":"rules"},
            {"role":"user","content":"first"},
            {"role":"assistant","content":"answer"},
            {"role":"user","content":"follow-up"}
        ]});
        let other = json!({"messages":[{"role":"user","content":"other"}]});
        let first_id = session_id(None, &first);
        assert_eq!(first_id, session_id(None, &later));
        assert_ne!(first_id, session_id(None, &other));
        assert!(valid_session(&first_id));
    }

    #[test]
    fn supports_responses_input_shape() {
        let first = json!({"input":"hello"});
        let later = json!({"input":[
            {"type":"message","role":"user","content":[{"type":"input_text","text":"hello"}]},
            {"role":"assistant","content":"answer"},
            {"role":"user","content":"follow-up"}
        ]});
        assert_eq!(session_id(None, &first), session_id(None, &later));

        let keyed = json!({"prompt_cache_key":"conversation-key","input":"hello"});
        assert_eq!(
            session_id(None, &keyed),
            session_id(
                None,
                &json!({"prompt_cache_key":"conversation-key","input":"hello"})
            )
        );
    }

    #[test]
    fn applies_header_only_to_commandcode_urls() {
        let body = json!({"messages":[{"role":"user","content":"hello"}]});
        let cmd = "https://api.commandcode.ai/provider/v1/chat/completions";
        let request = apply_request(reqwest::Client::new().post(cmd), None, &body, cmd)
            .build()
            .unwrap();
        assert_eq!(
            request
                .headers()
                .get(HEADER_NAME)
                .unwrap()
                .to_str()
                .unwrap(),
            session_id(None, &body)
        );

        let other = "https://example.com/v1/chat/completions";
        let request = apply_request(reqwest::Client::new().post(other), None, &body, other)
            .build()
            .unwrap();
        assert!(request.headers().get(HEADER_NAME).is_none());

        let mut headers = HeaderMap::new();
        apply_to_headers(&mut headers, None, &body, cmd);
        assert_eq!(
            headers.get(HEADER_NAME).unwrap().to_str().unwrap(),
            session_id(None, &body)
        );
        let mut headers = HeaderMap::new();
        apply_to_headers(&mut headers, None, &body, other);
        assert!(headers.get(HEADER_NAME).is_none());
    }

    #[test]
    fn forwards_canonical_header_value_for_commandcode_requests() {
        let body = json!({"messages":[{"role":"user","content":"hello"}]});
        let inbound = header("commandcode-session-id", "client-session");
        let cmd = "https://api.commandcode.ai/provider/v1/chat/completions";
        let request = apply_request(reqwest::Client::new().post(cmd), Some(&inbound), &body, cmd)
            .build()
            .unwrap();
        assert_eq!(
            request
                .headers()
                .get(HEADER_NAME)
                .unwrap()
                .to_str()
                .unwrap(),
            "client-session"
        );
    }
}
