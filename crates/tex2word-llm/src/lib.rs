//! Small provider-neutral client for OpenAI-style chat completion APIs.
//!
//! Configuration is loaded from environment variables so credentials never
//! enter source, manifests, reports, or command output. OpenAI-compatible
//! gateways and DeepSeek's compatible endpoint use the same wire format.

use std::fmt;
use std::fs;
use std::path::Path;
use std::time::Duration;

use base64::Engine;
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    OpenAi,
    DeepSeek,
    Compatible,
}

impl Provider {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "openai" | "gpt" => Self::OpenAi,
            "deepseek" | "deep-seek" => Self::DeepSeek,
            _ => Self::Compatible,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::DeepSeek => "deepseek",
            Self::Compatible => "compatible",
        }
    }
}

#[derive(Clone)]
pub struct LlmConfig {
    pub provider: Provider,
    pub api_url: String,
    pub api_key: String,
    pub model: String,
    pub timeout: Duration,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
}

impl fmt::Debug for LlmConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LlmConfig")
            .field("provider", &self.provider)
            .field("api_url", &self.api_url)
            .field("api_key", &"<REDACTED>")
            .field("model", &self.model)
            .field("timeout", &self.timeout)
            .field("temperature", &self.temperature)
            .field("max_tokens", &self.max_tokens)
            .finish()
    }
}

impl LlmConfig {
    /// Read configuration without printing or otherwise exposing the key.
    ///
    /// The shared gateway URL (`TEX2WORD_LLM_API_URL` or `XINGCHI_BASE_URL`)
    /// takes precedence over a provider-specific URL. If no URL is set, the
    /// default is `https://api.xingchiapi.com`, matching the review command.
    /// When only a provider-specific URL is configured, that provider's key
    /// is preferred over the shared gateway key.
    pub fn from_env() -> Result<Self, LlmError> {
        Self::from_env_with(|name| std::env::var(name).ok())
    }

    fn from_env_with(env_value: impl Fn(&str) -> Option<String>) -> Result<Self, LlmError> {
        let env_value = |name: &str| env_value(name).filter(|value| !value.trim().is_empty());
        let first_env = |names: &[&str]| names.iter().find_map(|name| env_value(name));
        let provider = env_value("TEX2WORD_LLM_PROVIDER")
            .map(|v| Provider::parse(&v))
            .unwrap_or(Provider::Compatible);
        let shared_url = first_env(&["TEX2WORD_LLM_API_URL", "XINGCHI_BASE_URL"]);
        let provider_url_name = match provider {
            Provider::OpenAi => "OPENAI_BASE_URL",
            Provider::DeepSeek => "DEEPSEEK_BASE_URL",
            Provider::Compatible => "XINGCHI_BASE_URL",
        };
        let provider_url = env_value(provider_url_name);
        let provider_endpoint = shared_url.is_none() && provider_url.is_some();
        let provider_key_name = match provider {
            Provider::OpenAi => "OPENAI_API_KEY",
            Provider::DeepSeek => "DEEPSEEK_API_KEY",
            Provider::Compatible => "XINGCHI_API_KEY",
        };
        let api_key = env_value("TEX2WORD_LLM_API_KEY")
            .or_else(|| {
                if provider_endpoint {
                    env_value(provider_key_name).or_else(|| env_value("XINGCHI_API_KEY"))
                } else {
                    env_value("XINGCHI_API_KEY").or_else(|| env_value(provider_key_name))
                }
            })
            .ok_or(LlmError::MissingEnv("TEX2WORD_LLM_API_KEY"))?;
        let api_url = shared_url
            .or(provider_url)
            .unwrap_or_else(|| "https://api.xingchiapi.com".to_string());
        let model = first_env(&[
            "TEX2WORD_LLM_MODEL",
            "XINGCHI_MODEL",
            if provider == Provider::DeepSeek {
                "DEEPSEEK_MODEL"
            } else {
                "OPENAI_MODEL"
            },
        ])
        .ok_or(LlmError::MissingEnv("TEX2WORD_LLM_MODEL"))?;
        let timeout = env_value("TEX2WORD_LLM_TIMEOUT_SECS")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(120);
        let temperature = env_value("TEX2WORD_LLM_TEMPERATURE").and_then(|v| v.parse::<f32>().ok());
        let max_tokens = env_value("TEX2WORD_LLM_MAX_TOKENS").and_then(|v| v.parse::<u32>().ok());
        Ok(Self {
            provider,
            api_url,
            api_key,
            model,
            timeout: Duration::from_secs(timeout.max(1)),
            temperature,
            max_tokens,
        })
    }

    pub fn new(
        provider: Provider,
        api_url: impl Into<String>,
        api_key: impl Into<String>,
        model: impl Into<String>,
    ) -> Self {
        Self {
            provider,
            api_url: api_url.into(),
            api_key: api_key.into(),
            model: model.into(),
            timeout: Duration::from_secs(120),
            temperature: None,
            max_tokens: None,
        }
    }

    fn endpoint(&self) -> String {
        endpoint_url(&self.api_url)
    }
}

fn endpoint_url(url: &str) -> String {
    let clean = url.trim_end_matches('/');
    if clean.ends_with("/chat/completions") {
        clean.to_string()
    } else if clean.ends_with("/v1") {
        format!("{clean}/chat/completions")
    } else {
        format!("{clean}/v1/chat/completions")
    }
}

#[derive(Debug, Clone)]
pub struct VisionImage {
    pub mime_type: String,
    pub bytes: Vec<u8>,
}

impl VisionImage {
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self, LlmError> {
        let path = path.as_ref();
        let bytes = fs::read(path).map_err(|source| LlmError::Io {
            path: path.display().to_string(),
            source,
        })?;
        Ok(Self {
            bytes,
            mime_type: mime_from_path(path),
        })
    }

    /// Load an image and cap its longest edge before sending it to a model.
    /// Pixel comparison should use the original image; this is only for the
    /// network payload.
    pub fn from_path_scaled(path: impl AsRef<Path>, max_side: u32) -> Result<Self, LlmError> {
        let path = path.as_ref();
        let bytes = fs::read(path).map_err(|source| LlmError::Io {
            path: path.display().to_string(),
            source,
        })?;
        Self::from_bytes_scaled(&bytes, mime_from_path(path), max_side)
    }

    pub fn from_bytes_scaled(
        bytes: &[u8],
        mime_type: impl Into<String>,
        max_side: u32,
    ) -> Result<Self, LlmError> {
        if max_side == 0 {
            return Err(LlmError::InvalidResponse(
                "image max_side must be positive".into(),
            ));
        }
        let decoded =
            image::load_from_memory(bytes).map_err(|error| LlmError::Image(error.to_string()))?;
        let (width, height) = image::GenericImageView::dimensions(&decoded);
        if width.max(height) <= max_side {
            return Ok(Self {
                mime_type: mime_type.into(),
                bytes: bytes.to_vec(),
            });
        }
        let resized = decoded.resize(max_side, max_side, image::imageops::FilterType::Lanczos3);
        let mut output = std::io::Cursor::new(Vec::new());
        resized
            .write_to(&mut output, image::ImageFormat::Png)
            .map_err(|error| LlmError::Image(error.to_string()))?;
        Ok(Self {
            mime_type: "image/png".into(),
            bytes: output.into_inner(),
        })
    }

    pub fn data_url(&self) -> String {
        let encoded = base64::engine::general_purpose::STANDARD.encode(&self.bytes);
        format!("data:{};base64,{encoded}", self.mime_type)
    }
}

fn mime_from_path(path: &Path) -> String {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        _ => "image/png",
    }
    .to_string()
}

#[derive(Debug)]
pub enum LlmError {
    MissingEnv(&'static str),
    InvalidResponse(String),
    Http(reqwest::Error),
    Io {
        path: String,
        source: std::io::Error,
    },
    Image(String),
    Json(serde_json::Error),
    Api {
        status: u16,
        message: String,
    },
}

impl fmt::Display for LlmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingEnv(name) => write!(f, "missing required environment variable {name}"),
            Self::InvalidResponse(message) => write!(f, "invalid LLM response: {message}"),
            Self::Http(error) => write!(f, "LLM request failed: {error}"),
            Self::Io { path, source } => write!(f, "cannot read image {path}: {source}"),
            Self::Image(error) => write!(f, "cannot resize image: {error}"),
            Self::Json(error) => write!(f, "invalid LLM JSON: {error}"),
            Self::Api { status, message } => write!(f, "LLM API returned HTTP {status}: {message}"),
        }
    }
}

impl std::error::Error for LlmError {}
impl From<reqwest::Error> for LlmError {
    fn from(error: reqwest::Error) -> Self {
        Self::Http(error)
    }
}
impl From<serde_json::Error> for LlmError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

#[derive(Clone)]
pub struct LlmClient {
    config: LlmConfig,
    http: Client,
}

impl LlmClient {
    pub fn new(config: LlmConfig) -> Result<Self, LlmError> {
        let http = Client::builder()
            .timeout(config.timeout)
            .user_agent("tex2word/llm")
            .build()?;
        Ok(Self { config, http })
    }

    pub fn from_env() -> Result<Self, LlmError> {
        Self::new(LlmConfig::from_env()?)
    }
    pub fn config(&self) -> &LlmConfig {
        &self.config
    }

    pub fn complete_json(
        &self,
        system_prompt: &str,
        user_prompt: &str,
        images: &[VisionImage],
    ) -> Result<Value, LlmError> {
        let mut content = vec![json!({"type": "text", "text": user_prompt})];
        content.extend(images.iter().map(|image| {
            json!({
                "type": "image_url",
                "image_url": { "url": image.data_url(), "detail": "high" }
            })
        }));
        let mut body = json!({
            "model": self.config.model,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": content }
            ],
            "response_format": { "type": "json_object" },
            "stream": false
        });
        if let Some(temperature) = self.config.temperature {
            body["temperature"] = json!(temperature);
        }
        if let Some(max_tokens) = self.config.max_tokens {
            body["max_tokens"] = json!(max_tokens);
        }

        let response = self
            .http
            .post(self.config.endpoint())
            .bearer_auth(&self.config.api_key)
            .json(&body)
            .send()?;
        let status = response.status();
        let text = response.text()?;
        if !status.is_success() {
            return Err(LlmError::Api {
                status: status.as_u16(),
                message: truncate_error(&text, &self.config.api_key),
            });
        }
        let envelope: ChatResponse = serde_json::from_str(&text)?;
        let raw = envelope
            .choices
            .first()
            .and_then(|choice| choice.message.content.as_deref())
            .ok_or_else(|| {
                LlmError::InvalidResponse("missing choices[0].message.content".to_string())
            })?;
        parse_json_content(raw)
    }

    pub fn list_models(&self) -> Result<Vec<String>, LlmError> {
        let response = self
            .http
            .get(models_url(&self.config.api_url))
            .bearer_auth(&self.config.api_key)
            .send()?;
        let status = response.status();
        let text = response.text()?;
        if !status.is_success() {
            return Err(LlmError::Api {
                status: status.as_u16(),
                message: truncate_error(&text, &self.config.api_key),
            });
        }
        let envelope: ModelsResponse = serde_json::from_str(&text)?;
        Ok(envelope.data.into_iter().map(|model| model.id).collect())
    }
}

fn models_url(url: &str) -> String {
    let clean = url.trim_end_matches('/');
    if clean.ends_with("/models") {
        clean.to_string()
    } else if clean.ends_with("/chat/completions") {
        format!("{}/models", clean.trim_end_matches("/chat/completions"))
    } else if clean.ends_with("/v1") {
        format!("{clean}/models")
    } else {
        format!("{clean}/v1/models")
    }
}

#[derive(Debug, Deserialize)]
struct ChatResponse {
    choices: Vec<Choice>,
}
#[derive(Debug, Deserialize)]
struct Choice {
    message: Message,
}
#[derive(Debug, Deserialize)]
struct Message {
    content: Option<String>,
}
#[derive(Debug, Deserialize)]
struct ModelsResponse {
    data: Vec<Model>,
}
#[derive(Debug, Deserialize)]
struct Model {
    id: String,
}

fn parse_json_content(content: &str) -> Result<Value, LlmError> {
    let trimmed = content.trim();
    if let Ok(value) = serde_json::from_str(trimmed) {
        return Ok(value);
    }
    let fence = char::from(96).to_string().repeat(3);
    let fenced_prefix = format!("{fence}json");
    let fenced = trimmed
        .strip_prefix(&fenced_prefix)
        .or_else(|| trimmed.strip_prefix(&fence))
        .and_then(|value| value.strip_suffix(&fence))
        .map(str::trim);
    fenced
        .map(serde_json::from_str)
        .transpose()?
        .ok_or_else(|| LlmError::InvalidResponse("message content is not JSON".to_string()))
}

fn truncate_error(text: &str, api_key: &str) -> String {
    const LIMIT: usize = 1000;
    // Redact the complete response before truncating. Truncating first can
    // leave the prefix of a key visible when the key crosses the limit.
    let redacted = if api_key.is_empty() {
        text.to_owned()
    } else {
        text.replace(api_key, "<REDACTED>")
    };
    let mut value = redacted.chars().take(LIMIT).collect::<String>();
    if redacted.chars().count() > LIMIT {
        value.push('…');
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn config_from_values(values: &[(&str, &str)]) -> Result<LlmConfig, LlmError> {
        LlmConfig::from_env_with(|name| {
            values
                .iter()
                .find_map(|(key, value)| (*key == name).then(|| (*value).to_string()))
        })
    }

    #[test]
    fn environment_config_defaults_to_the_review_commands_gateway() {
        for provider in ["openai", "deepseek", "compatible"] {
            let config = config_from_values(&[
                ("TEX2WORD_LLM_PROVIDER", provider),
                ("TEX2WORD_LLM_API_KEY", "fake-test-secret"),
                ("TEX2WORD_LLM_MODEL", "test-model"),
            ])
            .unwrap();
            assert_eq!(config.api_url, "https://api.xingchiapi.com");
        }
    }

    #[test]
    fn provider_endpoint_prefers_its_own_key_over_the_gateway_key() {
        for (provider, url_var, key_var) in [
            ("openai", "OPENAI_BASE_URL", "OPENAI_API_KEY"),
            ("deepseek", "DEEPSEEK_BASE_URL", "DEEPSEEK_API_KEY"),
        ] {
            let config = config_from_values(&[
                ("TEX2WORD_LLM_PROVIDER", provider),
                ("TEX2WORD_LLM_MODEL", "test-model"),
                ("XINGCHI_API_KEY", "fake-gateway-secret"),
                (url_var, "https://provider.example/v1"),
                (key_var, "fake-provider-secret"),
            ])
            .unwrap();
            assert_eq!(config.api_url, "https://provider.example/v1");
            assert_eq!(config.api_key, "fake-provider-secret");
        }
    }

    #[test]
    fn shared_endpoint_and_explicit_key_keep_their_precedence() {
        let values = [
            ("TEX2WORD_LLM_PROVIDER", "deepseek"),
            ("TEX2WORD_LLM_MODEL", "test-model"),
            ("XINGCHI_API_KEY", "fake-gateway-secret"),
            ("DEEPSEEK_BASE_URL", "https://provider.example/v1"),
            ("DEEPSEEK_API_KEY", "fake-provider-secret"),
        ];
        for url_var in ["TEX2WORD_LLM_API_URL", "XINGCHI_BASE_URL"] {
            let mut shared_values = values.to_vec();
            shared_values.push((url_var, "https://gateway.example/v1"));
            let config = config_from_values(&shared_values).unwrap();
            assert_eq!(config.api_url, "https://gateway.example/v1");
            assert_eq!(config.api_key, "fake-gateway-secret");
            shared_values.push(("TEX2WORD_LLM_API_KEY", "fake-explicit-secret"));
            assert_eq!(
                config_from_values(&shared_values).unwrap().api_key,
                "fake-explicit-secret"
            );
        }
    }

    #[test]
    fn endpoint_normalization() {
        assert_eq!(
            endpoint_url("https://example.com"),
            "https://example.com/v1/chat/completions"
        );
        assert_eq!(
            endpoint_url("https://example.com/v1/"),
            "https://example.com/v1/chat/completions"
        );
        assert_eq!(
            endpoint_url("https://example.com/v1/chat/completions"),
            "https://example.com/v1/chat/completions"
        );
        assert_eq!(
            models_url("https://example.com/v1/chat/completions"),
            "https://example.com/v1/models"
        );
    }

    #[test]
    fn api_key_is_redacted_from_error_body() {
        assert_eq!(
            truncate_error("gateway echoed secret abc123", "abc123"),
            "gateway echoed secret <REDACTED>"
        );
    }

    #[test]
    fn api_key_crossing_error_body_limit_is_redacted_before_truncation() {
        let prefix = "x".repeat(995);
        let error = truncate_error(&format!("{prefix}fake-test-secret"), "fake-test-secret");
        assert!(!error.contains("fake-"));
        assert_eq!(error, format!("{prefix}<REDA…"));
    }

    #[test]
    fn error_body_limit_applies_after_redacting_short_keys() {
        let error = truncate_error(&"a".repeat(1000), "a");
        assert_eq!(error.chars().count(), 1001);
        assert!(error.ends_with('…'));
    }

    #[test]
    fn error_body_limit_preserves_unicode_boundaries() {
        let text = "错".repeat(1001);
        assert_eq!(truncate_error(&text, ""), format!("{}…", "错".repeat(1000)));
    }

    #[test]
    fn parses_fenced_json() {
        let fence = char::from(96).to_string().repeat(3);
        let content = format!("{fence}json\n{{\"ok\":true}}\n{fence}");
        assert_eq!(parse_json_content(&content).unwrap()["ok"], true);
    }

    #[test]
    fn data_url_has_expected_mime() {
        let image = VisionImage {
            mime_type: "image/png".into(),
            bytes: vec![0, 1, 2],
        };
        assert!(image.data_url().starts_with("data:image/png;base64,"));
    }

    #[test]
    fn scaled_vision_images_obey_the_long_edge_limit() {
        let image = image::DynamicImage::ImageRgb8(image::RgbImage::new(40, 20));
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let scaled = VisionImage::from_bytes_scaled(png.get_ref(), "image/png", 8).unwrap();
        let decoded = image::load_from_memory(&scaled.bytes).unwrap();
        let (width, height) = image::GenericImageView::dimensions(&decoded);
        assert!(width.max(height) <= 8);
        assert_eq!(scaled.mime_type, "image/png");
    }

    #[test]
    fn sends_vision_requests_with_each_providers_endpoint_key_and_model() {
        let cases = [
            (
                Provider::OpenAi,
                "openai",
                "openai-test-secret",
                "gpt-vision-test",
            ),
            (
                Provider::DeepSeek,
                "deepseek",
                "deepseek-test-secret",
                "deepseek-vision-test",
            ),
            (
                Provider::Compatible,
                "compatible",
                "gateway-test-secret",
                "gateway-vision-test",
            ),
        ];

        for (provider, path, api_key, model) in cases {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buffer = [0u8; 4096];
                let mut expected_len = None;
                loop {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                    if let Some(header_end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                        if expected_len.is_none() {
                            let headers = String::from_utf8_lossy(&request[..header_end]);
                            expected_len = headers.lines().find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().ok())
                                    .flatten()
                            });
                        }
                        let body_start = header_end + 4;
                        if expected_len.is_some_and(|len| request.len() >= body_start + len) {
                            break;
                        }
                    }
                }
                let request_text = String::from_utf8(request).unwrap();
                let body = r#"{"choices":[{"message":{"content":"{\"ok\":true}"}}]}"#;
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .unwrap();
                request_text
            });
            let config = LlmConfig::new(
                provider,
                format!("http://{address}/{path}/v1"),
                api_key,
                model,
            );
            assert!(!format!("{config:?}").contains(api_key));
            let client = LlmClient::new(config).unwrap();
            let image = VisionImage {
                mime_type: "image/png".into(),
                bytes: vec![1, 2, 3],
            };
            let result = client.complete_json("system", "compare", &[image]).unwrap();
            assert_eq!(result["ok"], true);
            let request = server.join().unwrap();
            assert!(request.starts_with(&format!("POST /{path}/v1/chat/completions HTTP/1.1")));
            assert!(request
                .to_ascii_lowercase()
                .contains(&format!("authorization: bearer {api_key}")));
            assert!(request.contains(&format!("\"model\":\"{model}\"")));
            assert!(request.contains("image_url"));
            assert!(request.contains("data:image/png;base64,AQID"));
            assert!(request.contains("json_object"));
        }
    }
}
