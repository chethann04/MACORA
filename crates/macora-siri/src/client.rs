//! Multi-provider AI request builder and response parser (Gemini, OpenAI, Anthropic, Groq, Ollama, LM Studio).

use macora_config::{SiriConfig, SiriProvider, default_config_dir};
use serde_json::{Value, json};
use std::path::PathBuf;

/// DPAPI-encrypted secret file path for the user's AI API key (never written to `config.toml`).
pub fn siri_key_path() -> Option<PathBuf> {
    default_config_dir().map(|d| d.join("siri.key.dpapi"))
}

pub fn has_saved_api_key() -> bool {
    siri_key_path()
        .and_then(|p| macora_windows::dpapi::load_secret_dpapi(&p))
        .is_some()
}

pub fn save_api_key(key: &str) -> Result<(), String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Err("API key is empty".to_string());
    }
    let path = siri_key_path().ok_or_else(|| "cannot resolve config directory".to_string())?;
    macora_windows::dpapi::save_secret_dpapi(&path, trimmed)
}

pub fn clear_api_key() {
    if let Some(path) = siri_key_path() {
        macora_windows::dpapi::delete_secret(&path);
    }
}

pub fn load_api_key() -> Option<String> {
    siri_key_path().and_then(|p| macora_windows::dpapi::load_secret_dpapi(&p))
}

/// Build the HTTP URL, headers, and JSON body for the configured AI provider.
pub fn build_request(
    cfg: &SiriConfig,
    api_key: Option<&str>,
    prompt: &str,
) -> Result<(String, Vec<(String, String)>, String), String> {
    let model = if cfg.model.trim().is_empty() {
        cfg.provider.default_model()
    } else {
        cfg.model.trim()
    };
    let sys = cfg.system_prompt.trim();

    if cfg.provider.requires_api_key() && api_key.map(|k| k.trim().is_empty()).unwrap_or(true) {
        return Err(format!(
            "No API key saved for {}. Open MACORA Settings → Siri & AI to save your key.",
            cfg.provider.display_name()
        ));
    }

    match cfg.provider {
        SiriProvider::Gemini => {
            let key = api_key.unwrap().trim();
            let url = format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent?key={key}"
            );
            let body = json!({
                "system_instruction": { "parts": [{ "text": sys }] },
                "contents": [{ "role": "user", "parts": [{ "text": prompt }] }]
            })
            .to_string();
            Ok((url, Vec::new(), body))
        }
        SiriProvider::OpenAi => {
            let key = api_key.unwrap().trim();
            let url = "https://api.openai.com/v1/chat/completions".to_string();
            let headers = vec![("Authorization".to_string(), format!("Bearer {key}"))];
            let body = json!({
                "model": model,
                "messages": [
                    { "role": "system", "content": sys },
                    { "role": "user", "content": prompt }
                ]
            })
            .to_string();
            Ok((url, headers, body))
        }
        SiriProvider::Groq => {
            let key = api_key.unwrap().trim();
            let url = "https://api.groq.com/openai/v1/chat/completions".to_string();
            let headers = vec![("Authorization".to_string(), format!("Bearer {key}"))];
            let body = json!({
                "model": model,
                "messages": [
                    { "role": "system", "content": sys },
                    { "role": "user", "content": prompt }
                ]
            })
            .to_string();
            Ok((url, headers, body))
        }
        SiriProvider::Anthropic => {
            let key = api_key.unwrap().trim();
            let url = "https://api.anthropic.com/v1/messages".to_string();
            let headers = vec![
                ("x-api-key".to_string(), key.to_string()),
                ("anthropic-version".to_string(), "2023-06-01".to_string()),
            ];
            let body = json!({
                "model": model,
                "max_tokens": 1024,
                "system": sys,
                "messages": [{ "role": "user", "content": prompt }]
            })
            .to_string();
            Ok((url, headers, body))
        }
        SiriProvider::Ollama => {
            let base = cfg.local_endpoint.trim().trim_end_matches('/');
            let base = if base.is_empty() {
                "http://localhost:11434"
            } else {
                base
            };
            let url = format!("{base}/api/chat");
            let body = json!({
                "model": model,
                "stream": false,
                "messages": [
                    { "role": "system", "content": sys },
                    { "role": "user", "content": prompt }
                ]
            })
            .to_string();
            Ok((url, Vec::new(), body))
        }
        SiriProvider::LmStudio => {
            let base = cfg.local_endpoint.trim().trim_end_matches('/');
            let base = if base.is_empty() {
                "http://localhost:1234"
            } else {
                base
            };
            let url = format!("{base}/v1/chat/completions");
            let body = json!({
                "model": model,
                "messages": [
                    { "role": "system", "content": sys },
                    { "role": "user", "content": prompt }
                ]
            })
            .to_string();
            Ok((url, Vec::new(), body))
        }
    }
}

/// Extract assistant text reply from any supported provider's JSON response.
pub fn parse_response(provider: SiriProvider, status: u16, raw_json: &str) -> Result<String, String> {
    let val: Value = serde_json::from_str(raw_json)
        .map_err(|_| format!("HTTP {status}: invalid JSON response"))?;

    if status >= 400 {
        let msg = val
            .pointer("/error/message")
            .or_else(|| val.get("error"))
            .and_then(|v| v.as_str())
            .unwrap_or("request rejected by provider");
        return Err(format!("HTTP {status}: {msg}"));
    }

    let text = match provider {
        SiriProvider::Gemini => val
            .pointer("/candidates/0/content/parts/0/text")
            .and_then(|v| v.as_str()),
        SiriProvider::OpenAi | SiriProvider::Groq | SiriProvider::LmStudio => val
            .pointer("/choices/0/message/content")
            .and_then(|v| v.as_str()),
        SiriProvider::Anthropic => val
            .pointer("/content/0/text")
            .and_then(|v| v.as_str()),
        SiriProvider::Ollama => val
            .pointer("/message/content")
            .and_then(|v| v.as_str()),
    };

    text.map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Empty response from {}", provider.display_name()))
}

/// Blocking call intended to run on a spawned worker thread.
pub fn send_prompt_blocking(cfg: &SiriConfig, prompt: &str) -> Result<String, String> {
    let key = load_api_key();
    let (url, hdrs, body) = build_request(cfg, key.as_deref(), prompt)?;
    let hdr_refs: Vec<(&str, &str)> = hdrs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let (status, resp) = macora_windows::http::post_json(&url, &hdr_refs, &body)?;
    parse_response(cfg.provider, status, &resp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_and_parses_gemini_and_openai() {
        let mut cfg = SiriConfig::default();
        let (url, hdrs, body) = build_request(&cfg, Some("TESTKEY"), "hi").unwrap();
        assert!(url.contains("generativelanguage.googleapis.com"));
        assert!(hdrs.is_empty());
        assert!(body.contains("hi"));
        let parsed = parse_response(
            SiriProvider::Gemini,
            200,
            r#"{"candidates":[{"content":{"parts":[{"text":"Hello!"}]}}]}"#,
        )
        .unwrap();
        assert_eq!(parsed, "Hello!");

        cfg.provider = SiriProvider::OpenAi;
        cfg.model = "gpt-4o-mini".into();
        let (url2, hdrs2, _) = build_request(&cfg, Some("sk-123"), "ping").unwrap();
        assert!(url2.contains("api.openai.com"));
        assert_eq!(hdrs2[0].1, "Bearer sk-123");
        let parsed2 = parse_response(
            SiriProvider::OpenAi,
            200,
            r#"{"choices":[{"message":{"content":"Pong"}}]}"#,
        )
        .unwrap();
        assert_eq!(parsed2, "Pong");
    }

    #[test]
    fn ollama_requires_no_api_key() {
        let cfg = SiriConfig {
            provider: SiriProvider::Ollama,
            ..Default::default()
        };
        let (url, _, _) = build_request(&cfg, None, "hello").unwrap();
        assert!(url.ends_with("/api/chat"));
    }

    #[test]
    fn missing_key_returns_clear_error() {
        let cfg = SiriConfig::default();
        let err = build_request(&cfg, None, "hello").unwrap_err();
        assert!(err.contains("No API key"));
    }
}
