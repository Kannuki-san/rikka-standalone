use std::time::Duration;

use rikka_net::{StatusCode, Url};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::error::Error;

const ERROR_OBJECT: &str = "error";
const PROTON_BLOCKED: &str = "2028";
const GOOGLE_ERROR_INFO: &str = "type.googleapis.com/google.rpc.ErrorInfo";
const GOOGLE_RETRY_INFO: &str = "type.googleapis.com/google.rpc.RetryInfo";
const GOOGLE_VERIFIER: &str = "accounts.google.com";

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Envelope {
    Vendor { error: Reported },
    Codex { detail: String },
    Proton(Refused),
    Flat(Flat),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Refused {
    error: String,
    code: i64,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Reported {
    Body(Body),
    Said(String),
}

#[derive(Debug, Deserialize)]
struct Flat {
    message: String,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default, deserialize_with = "lenient")]
    code: String,
}

impl From<Envelope> for Body {
    fn from(envelope: Envelope) -> Body {
        match envelope {
            Envelope::Vendor {
                error: Reported::Body(error),
            } => error,
            Envelope::Vendor {
                error: Reported::Said(message),
            }
            | Envelope::Codex { detail: message } => Body {
                message,
                ..Body::default()
            },
            Envelope::Proton(Refused { error, code }) => Body {
                message: error,
                code: code.to_string(),
                ..Body::default()
            },
            Envelope::Flat(Flat {
                message,
                kind,
                code,
            }) => Body {
                message,
                kind,
                code,
                details: Value::Null,
            },
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct Body {
    #[serde(default)]
    message: String,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default, deserialize_with = "lenient")]
    code: String,
    #[serde(default)]
    details: Value,
}

impl Body {
    fn error_code(&self) -> String {
        self.details
            .get("error_code")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    }

    fn google_detail(&self, kind: &str) -> Option<&Value> {
        self.details
            .as_array()?
            .iter()
            .find(|detail| detail.get("@type").and_then(Value::as_str) == Some(kind))
    }

    fn google_retry_delay(&self) -> Option<Duration> {
        let delay = self.google_detail(GOOGLE_RETRY_INFO)?.get("retryDelay")?;
        let seconds = delay.as_str()?.strip_suffix('s')?.parse().ok()?;
        Duration::try_from_secs_f64(seconds).ok()
    }

    fn google_refusal(&self, retry_after: Option<Duration>) -> Option<Error> {
        let info = self.google_detail(GOOGLE_ERROR_INFO)?;
        match info.get("reason").and_then(Value::as_str)? {
            "VALIDATION_REQUIRED" => info
                .pointer("/metadata/validation_url")
                .and_then(Value::as_str)
                .and_then(google_verification),
            "QUOTA_EXHAUSTED" | "INSUFFICIENT_G1_CREDITS_BALANCE" => Some(Error::QuotaExceeded),
            "RATE_LIMIT_EXCEEDED" => Some(Error::RateLimited { retry_after }),
            "MODEL_CAPACITY_EXHAUSTED" => Some(Error::Overloaded),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(crate) enum Failure {
    Local(Error),
    Http(rikka_net::Error),
}

#[derive(Debug)]
pub(crate) struct Refusal {
    pub(crate) status: StatusCode,
    pub(crate) code: String,
    pub(crate) message: String,
}

impl Failure {
    pub(crate) fn is_unauthorized(&self) -> bool {
        matches!(self, Failure::Http(error) if error.status() == Some(StatusCode::UNAUTHORIZED))
    }

    pub(crate) fn refusal(&self) -> Option<Refusal> {
        let Failure::Http(error) = self else {
            return None;
        };
        let status = error.status()?;
        let body = read(error);
        Some(Refusal {
            status,
            code: body.error_code(),
            message: body.message,
        })
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Failure {
        Failure::Local(error)
    }
}

impl From<rikka_net::Error> for Failure {
    fn from(error: rikka_net::Error) -> Failure {
        Failure::Http(error)
    }
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Error {
        match failure {
            Failure::Local(error) => error,
            Failure::Http(error) => translate(error),
        }
    }
}

fn lenient<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::String(code) => code,
        Value::Number(code) => code.to_string(),
        _ => String::new(),
    })
}

pub(crate) fn streamed(chunk: &Value) -> Option<Error> {
    let carried = chunk.get("error").is_some_and(|error| !error.is_null())
        || chunk.get("object").and_then(Value::as_str) == Some(ERROR_OBJECT);
    if !carried {
        return None;
    }
    let body = Envelope::deserialize(chunk)
        .map(Body::from)
        .unwrap_or_default();
    Some(match is_overflow(&body) {
        true => Error::ContextOverflow,
        false => body
            .google_refusal(body.google_retry_delay())
            .unwrap_or_else(|| Error::Rejected(describe(&body))),
    })
}

pub fn google_verification(page: &str) -> Option<Error> {
    Url::parse(page)
        .ok()
        .filter(|page| page.scheme() == "https" && page.host_str() == Some(GOOGLE_VERIFIER))
        .map(|page| Error::Unverified { url: page.into() })
}

pub fn translate(error: rikka_net::Error) -> Error {
    if error.is_cancelled() {
        return Error::Cancelled;
    }
    if error.is_timeout() {
        return Error::Timeout;
    }
    if error.is_connect() {
        return Error::Connect(Box::new(error));
    }

    let Some(status) = error.status() else {
        return Error::Transport(Box::new(error));
    };

    let retry_after = error.retry_after();
    let body = read(&error);
    from_status(status, retry_after, &body)
}

impl From<rikka_oauth::Error> for Error {
    fn from(error: rikka_oauth::Error) -> Error {
        match error {
            rikka_oauth::Error::Http(error) => translate(error),
            rikka_oauth::Error::TimedOut => Error::Timeout,
            rikka_oauth::Error::ServerResponse(refusal) => match refusal.status() {
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Error::Unauthorized,
                StatusCode::TOO_MANY_REQUESTS => Error::RateLimited { retry_after: None },
                _ if refusal.is_expired() => Error::Expired,
                _ => Error::Login(refusal.to_string()),
            },
            rikka_oauth::Error::InvalidHeader(_) => Error::Rejected(error.to_string()),
            rikka_oauth::Error::InvalidUrl(address) => Error::InvalidEndpoint(address),
            error => Error::Login(error.to_string()),
        }
    }
}

fn read(error: &rikka_net::Error) -> Body {
    let status = match error {
        rikka_net::Error::Status(status) => status,
        rikka_net::Error::RetriesExhausted { source, .. } => return read(source),
        _ => return Body::default(),
    };

    status
        .json::<Envelope>()
        .map(Body::from)
        .unwrap_or_else(|| Body {
            message: status.body().to_owned(),
            ..Body::default()
        })
}

fn is_overflow(body: &Body) -> bool {
    OVERFLOW_KINDS.contains(&body.code.as_str())
        || OVERFLOW_KINDS.contains(&body.kind.as_str())
        || is_too_long(body)
}

const OVERFLOW_KINDS: [&str; 2] = ["context_length_exceeded", "exceed_context_size_error"];

fn from_status(status: StatusCode, retry_after: Option<Duration>, body: &Body) -> Error {
    if OVERFLOW_KINDS.contains(&body.code.as_str()) || OVERFLOW_KINDS.contains(&body.kind.as_str())
    {
        return Error::ContextOverflow;
    }
    if body.code == "insufficient_quota" || body.code == "billing_hard_limit_reached" {
        return Error::QuotaExceeded;
    }
    if body.code == "model_not_found" {
        return Error::UnknownModel(describe(body));
    }
    let retry_after = body.google_retry_delay().or(retry_after);
    if let Some(refusal) = body.google_refusal(retry_after) {
        return refusal;
    }

    match status {
        StatusCode::FORBIDDEN if body.google_detail(GOOGLE_ERROR_INFO).is_some() => {
            Error::Rejected(describe(body))
        }
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Error::Unauthorized,
        StatusCode::NOT_FOUND => Error::UnknownModel(describe(body)),
        StatusCode::PAYMENT_REQUIRED => Error::QuotaExceeded,
        StatusCode::TOO_MANY_REQUESTS if body.code == PROTON_BLOCKED => Error::QuotaExceeded,
        StatusCode::TOO_MANY_REQUESTS => Error::RateLimited { retry_after },
        StatusCode::PAYLOAD_TOO_LARGE => Error::ContextOverflow,
        _ if status.is_server_error() => Error::Overloaded,
        StatusCode::BAD_REQUEST if is_too_long(body) => Error::ContextOverflow,
        _ => Error::Rejected(describe(body)),
    }
}

fn is_too_long(body: &Body) -> bool {
    let message = body.message.to_ascii_lowercase();
    message.contains("prompt is too long")
        || message.contains("too many total text bytes")
        || message.contains("exceed context limit")
        || message.contains("context length is only")
        || message.contains("context length of only")
        || message.contains("maximum context length")
        || message.contains("exceeds the available context size")
        || message.contains("exceeds the maximum number of tokens allowed")
        || message.contains("context window")
}

fn describe(body: &Body) -> String {
    match (body.message.is_empty(), body.kind.is_empty()) {
        (false, _) => body.message.clone(),
        (true, false) => body.kind.clone(),
        (true, true) => "no reason given".to_owned(),
    }
}
