#![forbid(unsafe_code)]

//! Outbound DingTalk custom robot webhook notifications for claimed drops.
//!
//! Both the webhook URL (which contains the `access_token`) and the optional
//! HMAC-SHA256 signing secret are secrets: they are only ever used to sign and
//! send requests, and are never included in error messages, activity events,
//! logs, or the public view.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::{sync::Semaphore, time::Instant};
use tokio_util::sync::CancellationToken;

use crate::{
    random_hex,
    store::{atomic_json, read_json},
};

const DINGTALK_HOST: &str = "oapi.dingtalk.com";
const DINGTALK_PATH: &str = "/robot/send";
const HMAC_BLOCK_SIZE: usize = 64;
const MAX_URL_LEN: usize = 2048;
const MAX_SECRET_LEN: usize = 256;
const MAX_RESPONSE_BYTES: usize = 65536;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct DingtalkView {
    pub enabled: bool,
    pub include_image: bool,
    pub bypass_proxy: bool,
    pub notification_accounts: Option<Vec<u64>>,
    pub url_configured: bool,
    pub url_hint: String,
    pub secret_configured: bool,
    pub revision: String,
    pub unreadable: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DingtalkUpdate {
    pub revision: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub include_image: bool,
    #[serde(default = "default_true")]
    pub bypass_proxy: bool,
    #[serde(default)]
    pub notification_accounts: Option<Vec<u64>>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub secret: String,
    #[serde(default)]
    pub clear_secret: bool,
    #[serde(default)]
    pub remove: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DingtalkError {
    #[error("dingtalk_invalid")]
    Invalid,
    #[error("settings_conflict")]
    Conflict,
    #[error("dingtalk_storage")]
    Storage,
    #[error("dingtalk_disabled")]
    Disabled,
    #[error("dingtalk_busy")]
    Busy,
    #[error("dingtalk_failed")]
    Delivery,
    #[error("dingtalk_cancelled")]
    Cancelled,
}

impl DingtalkError {
    pub fn code(self) -> &'static str {
        match self {
            Self::Invalid => "dingtalk_invalid",
            Self::Conflict => "settings_conflict",
            Self::Storage => "dingtalk_storage",
            Self::Disabled => "dingtalk_disabled",
            Self::Busy => "dingtalk_busy",
            Self::Delivery => "dingtalk_failed",
            Self::Cancelled => "dingtalk_cancelled",
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Config {
    enabled: bool,
    url: String,
    #[serde(default)]
    secret: String,
    #[serde(default = "default_true")]
    include_image: bool,
    #[serde(default = "default_true")]
    bypass_proxy: bool,
    #[serde(default)]
    notification_accounts: Option<Vec<u64>>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            url: String::new(),
            secret: String::new(),
            include_image: false,
            bypass_proxy: true,
            notification_accounts: None,
        }
    }
}

/// Validates and normalizes a DingTalk custom robot webhook URL.
///
/// Enforces HTTPS-only, the official DingTalk OpenAPI host allowlist,
/// `/robot/send` path, non-empty `access_token` query parameter, no userinfo or
/// non-default port, rejects CR/LF and other control characters, strips any
/// pre-existing `timestamp` / `sign` query parameters, and strips any URL fragment.
fn normalize_url(raw: &str) -> Option<String> {
    if raw.is_empty()
        || raw.len() > MAX_URL_LEN
        || raw.contains(":///")
        || raw.chars().any(char::is_control)
    {
        return None;
    }
    let mut parsed = url::Url::parse(raw).ok()?;
    if parsed.scheme() != "https"
        || parsed.host_str() != Some(DINGTALK_HOST)
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
        || parsed.path() != DINGTALK_PATH
    {
        return None;
    }
    let kept_pairs: Vec<(String, String)> = parsed
        .query_pairs()
        .filter(|(k, _)| k != "timestamp" && k != "sign")
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let has_token = kept_pairs
        .iter()
        .any(|(k, v)| k == "access_token" && !v.trim().is_empty());
    if !has_token {
        return None;
    }
    parsed.set_query(None);
    {
        let mut query = parsed.query_pairs_mut();
        for (k, v) in kept_pairs {
            query.append_pair(&k, &v);
        }
    }
    parsed.set_fragment(None);
    Some(parsed.to_string())
}

fn valid_secret(secret: &str) -> bool {
    secret.len() <= MAX_SECRET_LEN && !secret.chars().any(char::is_control)
}

impl Config {
    fn valid(&self) -> bool {
        self.url.len() <= MAX_URL_LEN
            && !self.url.chars().any(char::is_control)
            && valid_secret(&self.secret)
            && self.notification_accounts.as_ref().is_none_or(|accounts| {
                // Bound native selection payloads independently of the installation's account count.
                accounts.len() <= 1024 * 1024 / size_of::<u64>()
                    && accounts.iter().all(|id| *id > 0)
            })
            && (!self.enabled || !self.url.is_empty())
            && (self.url.is_empty() || normalize_url(&self.url).is_some())
    }
}

fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.eq_ignore_ascii_case("[::1]")
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn production_url_ok(url: &str) -> bool {
    url.is_empty()
        || normalize_url(url)
            .and_then(|normalized| url::Url::parse(&normalized).ok())
            .and_then(|parsed| parsed.host_str().map(str::to_owned))
            .is_some_and(|host| !is_loopback(&host))
}

fn mask_url(url: &str) -> String {
    if url.is_empty() {
        return String::new();
    }
    let Ok(parsed) = url::Url::parse(url) else {
        return String::new();
    };
    let Some(host) = parsed.host_str() else {
        return String::new();
    };
    // Drop query strings and fragments entirely so access_token and sign are never exposed.
    format!("{}://{host}{}", "https", parsed.path())
}

/// Pure-Rust HMAC-SHA256 using `sha2::Sha256` (RFC 2104 / RFC 4231).
fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut key_block = [0u8; HMAC_BLOCK_SIZE];
    if key.len() > HMAC_BLOCK_SIZE {
        let hashed = Sha256::digest(key);
        key_block[..32].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; HMAC_BLOCK_SIZE];
    let mut opad = [0x5cu8; HMAC_BLOCK_SIZE];
    for i in 0..HMAC_BLOCK_SIZE {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let outer_hash = outer.finalize();

    let mut out = [0u8; 32];
    out.copy_from_slice(&outer_hash);
    out
}

/// Computes the DingTalk custom robot signature (`Base64(HMAC-SHA256(secret, "{timestamp}\n{secret}"))`).
fn sign_dingtalk(timestamp_ms: u64, secret: &str) -> String {
    let string_to_sign = format!("{timestamp_ms}\n{secret}");
    let mac = hmac_sha256(secret.as_bytes(), string_to_sign.as_bytes());
    STANDARD.encode(mac)
}

/// Builds the signed request URL, stripping any fragment and appending URL-encoded
/// `timestamp` and `sign` query parameters when a signing secret is configured.
fn build_request_url(
    base_url: &str,
    secret: &str,
    timestamp_ms: u64,
) -> Result<String, DingtalkError> {
    let mut parsed = url::Url::parse(base_url).map_err(|_| DingtalkError::Invalid)?;
    parsed.set_fragment(None);
    if !secret.is_empty() {
        let sign = sign_dingtalk(timestamp_ms, secret);
        parsed
            .query_pairs_mut()
            .append_pair("timestamp", &timestamp_ms.to_string())
            .append_pair("sign", &sign);
    }
    Ok(parsed.to_string())
}

fn current_timestamp_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Strictly validates a DingTalk JSON API response: requires HTTP 2xx and JSON body
/// with integer `errcode == 0`.
fn check_dingtalk_response(status: reqwest::StatusCode, body: &[u8]) -> Result<(), DingtalkError> {
    if !status.is_success() {
        return Err(DingtalkError::Delivery);
    }
    let value: Value = serde_json::from_slice(body).map_err(|_| DingtalkError::Delivery)?;
    if value.get("errcode").and_then(Value::as_i64) == Some(0) {
        Ok(())
    } else {
        Err(DingtalkError::Delivery)
    }
}

fn escape_markdown(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(
            ch,
            '\\' | '*' | '_' | '~' | '|' | '`' | '[' | ']' | '(' | ')'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn markdown_field(value: &str) -> String {
    let escaped = escape_markdown(value);
    if escaped.chars().count() <= 480 {
        return escaped;
    }
    let mut out: String = escaped.chars().take(479).collect();
    while out.ends_with('\\') {
        out.pop();
    }
    out.push('…');
    out
}

fn claim_body(config: &Config, claim: &super::Claim, account_name: Option<&str>) -> Value {
    let mut text = format!(
        "### Drop claimed\n\n- **Game:** {}\n- **Campaign:** {}\n- **Reward:** {}\n",
        markdown_field(&claim.game),
        markdown_field(&claim.campaign),
        markdown_field(&claim.reward),
    );
    if let Some(name) = account_name {
        text.push_str(&format!("- **Account:** {}\n", markdown_field(name)));
    }
    if config.include_image
        && let Some(image) = super::preview_url(&claim.image_url)
    {
        text.push_str(&format!("\n![Reward]({image})\n"));
    }
    json!({
        "msgtype": "markdown",
        "markdown": {
            "title": "Drop claimed",
            "text": text,
        },
    })
}

fn test_body() -> Value {
    json!({
        "msgtype": "markdown",
        "markdown": {
            "title": "DingTalk connection test",
            "text": "### DingTalk connection test\n\nYou will receive notifications here when drops are claimed.",
        },
    })
}

async fn read_bounded_body(mut response: reqwest::Response) -> Result<Vec<u8>, DingtalkError> {
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| DingtalkError::Delivery)?
    {
        if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(DingtalkError::Delivery);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

struct State {
    config: Config,
    revision: String,
    file_unreadable: bool,
    epoch: u64,
    cancel: CancellationToken,
    next_send: Instant,
}

enum SendKind<'a> {
    Claim(&'a super::Claim, Option<&'a str>),
    Test,
}

pub struct Dingtalk {
    path: PathBuf,
    state: Mutex<State>,
    pub(crate) writes: Arc<Semaphore>,
    delivery: Semaphore,
    client: Mutex<Option<(String, reqwest::Client)>>,
    pub(crate) failed: AtomicBool,
    allow_test_url: bool,
}

impl Dingtalk {
    pub fn open(directory: &Path) -> anyhow::Result<Self> {
        let path = directory.join("dingtalk.json");
        let (config, file_unreadable) = match read_json::<Config>(&path) {
            Ok(Some(config)) if config.valid() => (config, false),
            Ok(None) => (Config::default(), false),
            _ => (Config::default(), true),
        };
        Ok(Self {
            path,
            state: Mutex::new(State {
                config,
                revision: random_hex::<16>()?,
                file_unreadable,
                epoch: 0,
                cancel: CancellationToken::new(),
                next_send: Instant::now(),
            }),
            writes: Arc::new(Semaphore::new(1)),
            delivery: Semaphore::new(1),
            client: Mutex::new(None),
            failed: AtomicBool::new(false),
            allow_test_url: false,
        })
    }

    #[cfg(test)]
    fn allow_local_http(&mut self) {
        self.allow_test_url = true;
    }

    fn unreadable(&self, state: &State) -> bool {
        state.file_unreadable || (!self.allow_test_url && !production_url_ok(&state.config.url))
    }

    pub fn view(&self) -> DingtalkView {
        let state = self.state.lock().unwrap();
        DingtalkView {
            enabled: state.config.enabled,
            include_image: state.config.include_image,
            bypass_proxy: state.config.bypass_proxy,
            notification_accounts: state.config.notification_accounts.clone(),
            url_configured: !state.config.url.is_empty(),
            url_hint: mask_url(&state.config.url),
            secret_configured: !state.config.secret.is_empty(),
            revision: state.revision.clone(),
            unreadable: self.unreadable(&state),
        }
    }

    pub fn claim_enabled(&self, account: u64) -> bool {
        let state = self.state.lock().unwrap();
        state.config.enabled
            && state
                .config
                .notification_accounts
                .as_ref()
                .is_none_or(|accounts| accounts.contains(&account))
    }

    pub fn epoch(&self) -> u64 {
        self.state.lock().unwrap().epoch
    }

    pub fn cancel_pending(&self) {
        let mut state = self.state.lock().unwrap();
        state.cancel.cancel();
        state.cancel = CancellationToken::new();
        state.epoch = state.epoch.wrapping_add(1);
    }

    pub(crate) fn save(&self, update: DingtalkUpdate) -> Result<DingtalkView, DingtalkError> {
        let state = self.state.lock().unwrap();
        if update.revision != state.revision {
            return Err(DingtalkError::Conflict);
        }
        if self.unreadable(&state) {
            return Err(DingtalkError::Storage);
        }
        let config = if update.remove {
            Config::default()
        } else {
            let raw_url = update.url.trim();
            let url = if raw_url.is_empty() {
                state.config.url.clone()
            } else if self.allow_test_url {
                if raw_url.len() > MAX_URL_LEN || raw_url.chars().any(char::is_control) {
                    return Err(DingtalkError::Invalid);
                }
                let mut parsed = url::Url::parse(raw_url).map_err(|_| DingtalkError::Invalid)?;
                parsed.set_fragment(None);
                parsed.to_string()
            } else {
                normalize_url(raw_url).ok_or(DingtalkError::Invalid)?
            };
            let raw_secret = update.secret.trim();
            let secret = if update.clear_secret {
                String::new()
            } else if raw_secret.is_empty() {
                state.config.secret.clone()
            } else {
                if !valid_secret(raw_secret) {
                    return Err(DingtalkError::Invalid);
                }
                raw_secret.to_owned()
            };
            Config {
                enabled: update.enabled,
                include_image: update.include_image,
                bypass_proxy: update.bypass_proxy,
                notification_accounts: update.notification_accounts.map(|mut accounts| {
                    accounts.sort_unstable();
                    accounts.dedup();
                    accounts
                }),
                url,
                secret,
            }
        };
        if !self.allow_test_url && (!config.valid() || !production_url_ok(&config.url)) {
            return Err(DingtalkError::Invalid);
        }
        if self.allow_test_url {
            let accounts_ok = config
                .notification_accounts
                .as_ref()
                .is_none_or(|accounts| {
                    accounts.len() <= 1024 * 1024 / size_of::<u64>()
                        && accounts.iter().all(|id| *id > 0)
                });
            if !accounts_ok
                || !valid_secret(&config.secret)
                || (config.enabled && config.url.is_empty())
            {
                return Err(DingtalkError::Invalid);
            }
        }
        let revision = random_hex::<16>().map_err(|_| DingtalkError::Storage)?;
        drop(state);
        atomic_json(&self.path, &config).map_err(|_| DingtalkError::Storage)?;
        let mut state = self.state.lock().unwrap();
        state.cancel.cancel();
        state.cancel = CancellationToken::new();
        state.epoch = state.epoch.wrapping_add(1);
        state.config = config;
        state.revision = revision;
        drop(state);
        Ok(self.view())
    }

    fn client(&self, proxy: &str, bypass_proxy: bool) -> Result<reqwest::Client, DingtalkError> {
        let effective_proxy = if bypass_proxy { "" } else { proxy };
        let mut cached = self.client.lock().unwrap();
        if let Some((saved, client)) = &*cached
            && saved == effective_proxy
        {
            return Ok(client.clone());
        }
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15));
        if bypass_proxy {
            builder = builder.no_proxy();
        } else if !effective_proxy.is_empty() {
            builder = builder
                .proxy(reqwest::Proxy::all(effective_proxy).map_err(|_| DingtalkError::Delivery)?);
        }
        let client = builder.build().map_err(|_| DingtalkError::Delivery)?;
        *cached = Some((effective_proxy.to_owned(), client.clone()));
        Ok(client)
    }

    async fn send(
        &self,
        epoch: u64,
        proxy: &str,
        shutdown: &CancellationToken,
        kind: SendKind<'_>,
    ) -> Result<(), DingtalkError> {
        if self.delivery.is_closed() {
            return Err(DingtalkError::Disabled);
        }
        let (config, cancel) = {
            let state = self.state.lock().unwrap();
            if state.epoch != epoch {
                return Err(DingtalkError::Cancelled);
            }
            if self.unreadable(&state) {
                return Err(DingtalkError::Storage);
            }
            if !state.config.enabled
                || (!self.allow_test_url && !production_url_ok(&state.config.url))
            {
                return Err(DingtalkError::Disabled);
            }
            if let SendKind::Claim(claim, _) = &kind
                && !state
                    .config
                    .notification_accounts
                    .as_ref()
                    .is_none_or(|accounts| accounts.contains(&claim.account))
            {
                return Err(DingtalkError::Disabled);
            }
            (state.config.clone(), state.cancel.clone())
        };
        let operation = async {
            let _permit = if matches!(&kind, SendKind::Test) {
                self.delivery
                    .try_acquire()
                    .map_err(|_| DingtalkError::Busy)?
            } else {
                self.delivery
                    .acquire()
                    .await
                    .map_err(|_| DingtalkError::Cancelled)?
            };
            let next = self.state.lock().unwrap().next_send;
            tokio::time::sleep_until(next).await;
            {
                let state = self.state.lock().unwrap();
                if state.epoch != epoch || self.unreadable(&state) || !state.config.enabled {
                    return Err(DingtalkError::Cancelled);
                }
            }
            let client = self.client(proxy, config.bypass_proxy)?;
            let body = match kind {
                SendKind::Claim(claim, name) => claim_body(&config, claim, name),
                SendKind::Test => test_body(),
            };
            // The URL carries access_token and sign: never format transport errors or response bodies.
            let target_url =
                build_request_url(&config.url, &config.secret, current_timestamp_ms())?;
            self.state.lock().unwrap().next_send = Instant::now() + Duration::from_secs(3);
            let response = client
                .post(target_url)
                .json(&body)
                .send()
                .await
                .map_err(|_| DingtalkError::Delivery)?;
            let status = response.status();
            let resp_body = read_bounded_body(response).await?;
            check_dingtalk_response(status, &resp_body)
        };
        tokio::select! { biased;
            _ = shutdown.cancelled() => Err(DingtalkError::Cancelled),
            _ = cancel.cancelled() => Err(DingtalkError::Cancelled),
            outcome = tokio::time::timeout(Duration::from_secs(55), operation) => {
                outcome.unwrap_or(Err(DingtalkError::Delivery))
            }
        }
    }

    pub async fn send_claim(
        &self,
        claim: &super::Claim,
        account_name: Option<&str>,
        proxy: &str,
        shutdown: &CancellationToken,
    ) -> Result<(), DingtalkError> {
        tokio::select! { biased;
            _ = claim.cancel.cancelled() => Err(DingtalkError::Cancelled),
            result = self.send(claim.dingtalk_epoch, proxy, shutdown, SendKind::Claim(claim, account_name)) => result,
        }
    }

    pub async fn send_test(
        &self,
        proxy: &str,
        shutdown: &CancellationToken,
    ) -> Result<(), DingtalkError> {
        self.send(self.epoch(), proxy, shutdown, SendKind::Test)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    fn make_url(scheme: &str, host: &str, path_and_query: &str) -> String {
        let mut s = String::from(scheme);
        s.push_str("://");
        s.push_str(host);
        s.push_str(path_and_query);
        s
    }

    fn update(service: &Dingtalk, url: &str, secret: &str) -> DingtalkUpdate {
        DingtalkUpdate {
            revision: service.view().revision,
            enabled: true,
            include_image: false,
            bypass_proxy: true,
            notification_accounts: None,
            url: url.into(),
            secret: secret.into(),
            clear_secret: false,
            remove: false,
        }
    }

    fn claim(service: &Dingtalk) -> crate::notifications::Claim {
        crate::notifications::Claim {
            cancel: CancellationToken::new(),
            account: 1,
            drop_id: "drop-1".into(),
            game: "Game".into(),
            campaign: "Campaign".into(),
            reward: "Reward".into(),
            image_url: String::new(),
            epoch: 0,
            webhook_epoch: 0,
            dingtalk_epoch: service.epoch(),
        }
    }

    #[test]
    fn hmac_sha256_matches_rfc4231_test_case_2_and_test_case_6() {
        // RFC 4231 Test Case 2 (short key: "Jefe")
        let tc2 = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex::encode(tc2),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );

        // RFC 4231 Test Case 6 (131-byte key, exercises key.len() > 64 branch)
        let key = [0xaau8; 131];
        let tc6 = hmac_sha256(
            &key,
            b"Test Using Larger Than Block-Size Key - Hash Key First",
        );
        assert_eq!(
            hex::encode(tc6),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn url_validation_enforces_https_host_path_token_no_control_chars_and_strips_fragment() {
        let valid = make_url("https", DINGTALK_HOST, "/robot/send?access_token=abc123");
        assert_eq!(normalize_url(&valid).as_deref(), Some(valid.as_str()));

        let with_fragment = make_url(
            "https",
            DINGTALK_HOST,
            "/robot/send?access_token=abc123#frag",
        );
        assert_eq!(
            normalize_url(&with_fragment).as_deref(),
            Some(valid.as_str())
        );

        let with_stale_signature = make_url(
            "https",
            DINGTALK_HOST,
            "/robot/send?access_token=abc123&timestamp=1700000000000&sign=old%2Bsig%3D#frag",
        );
        assert_eq!(
            normalize_url(&with_stale_signature).as_deref(),
            Some(valid.as_str())
        );

        let evil_host = format!("{DINGTALK_HOST}.evil");
        let user_host = format!("user:pass@{DINGTALK_HOST}");
        let port_host = format!("{DINGTALK_HOST}:8443");
        let bad_cases = [
            String::new(),
            make_url("http", DINGTALK_HOST, "/robot/send?access_token=abc123"),
            make_url("https", &evil_host, "/robot/send?access_token=abc123"),
            make_url("https", "other.local", "/robot/send?access_token=abc123"),
            make_url("https", DINGTALK_HOST, "/other?access_token=abc123"),
            make_url("https", DINGTALK_HOST, "/robot/send"),
            make_url("https", DINGTALK_HOST, "/robot/send?access_token="),
            make_url("https", &user_host, "/robot/send?access_token=abc123"),
            make_url("https", &port_host, "/robot/send?access_token=abc123"),
            make_url("https", "", "/robot/send?access_token=abc123"),
            make_url(
                "https",
                DINGTALK_HOST,
                "/robot/send?access_token=abc\r\n123",
            ),
            make_url("https", DINGTALK_HOST, "/robot/send?access_token=abc\n123"),
            make_url("https", DINGTALK_HOST, "/robot/send?access_token=abc\0123"),
        ];
        for bad in bad_cases {
            assert_eq!(normalize_url(&bad), None, "expected rejection for {bad:?}");
        }
    }

    #[test]
    fn build_request_url_appends_encoded_timestamp_and_sign_and_strips_fragment() {
        let base = make_url(
            "https",
            DINGTALK_HOST,
            "/robot/send?access_token=SECRET_TOKEN#strip",
        );
        let unsigned = build_request_url(&base, "", 1700000000000).unwrap();
        assert_eq!(
            unsigned,
            make_url(
                "https",
                DINGTALK_HOST,
                "/robot/send?access_token=SECRET_TOKEN"
            )
        );
        assert!(!unsigned.contains('#'));
        assert!(!unsigned.contains("timestamp="));
        assert!(!unsigned.contains("sign="));

        let secret = "SECtestsecret123";
        let ts = 1700000000000u64;
        let signed = build_request_url(&base, secret, ts).unwrap();
        let parsed = url::Url::parse(&signed).unwrap();
        assert!(parsed.fragment().is_none());
        let pairs: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(
            pairs.get("access_token").map(String::as_str),
            Some("SECRET_TOKEN")
        );
        assert_eq!(
            pairs.get("timestamp").map(String::as_str),
            Some("1700000000000")
        );
        assert_eq!(
            pairs.get("sign").map(String::as_str),
            Some(sign_dingtalk(ts, secret).as_str())
        );
    }

    #[test]
    fn config_parsing_and_view_mask_secrets() {
        let url_with_frag = make_url(
            "https",
            DINGTALK_HOST,
            "/robot/send?access_token=SECRET_TOKEN_XYZ#frag",
        );
        let raw = serde_json::json!({
            "enabled": true,
            "url": make_url("https", DINGTALK_HOST, "/robot/send?access_token=SECRET_TOKEN_XYZ"),
            "secret": "SEC_SUPER_SECRET",
        })
        .to_string();
        let cfg: Config = serde_json::from_str(&raw).unwrap();
        assert!(cfg.valid());
        assert!(cfg.include_image);

        let dir = tempfile::tempdir().unwrap();
        let service = Dingtalk::open(dir.path()).unwrap();
        let view = service
            .save(update(&service, &url_with_frag, "SEC_SUPER_SECRET"))
            .unwrap();
        assert!(view.url_configured);
        assert!(view.secret_configured);
        assert_eq!(
            view.url_hint,
            make_url("https", DINGTALK_HOST, "/robot/send")
        );
        let serialized = serde_json::to_string(&view).unwrap();
        assert!(!serialized.contains("SECRET_TOKEN_XYZ"));
        assert!(!serialized.contains("SEC_SUPER_SECRET"));

        // Reject control characters in signing secret
        let bad_secret = update(
            &service,
            &make_url("https", DINGTALK_HOST, "/robot/send?access_token=abc"),
            "SEC\nBAD",
        );
        assert_eq!(service.save(bad_secret), Err(DingtalkError::Invalid));

        // clear_secret removes signing secret while preserving URL
        let mut clear = update(&service, "", "");
        clear.clear_secret = true;
        let cleared = service.save(clear).unwrap();
        assert!(cleared.url_configured);
        assert!(!cleared.secret_configured);

        let reloaded = Dingtalk::open(dir.path()).unwrap();
        assert!(reloaded.view().enabled);
        assert!(reloaded.view().url_configured);
        assert!(!reloaded.view().secret_configured);
    }

    #[test]
    fn save_trims_signing_secret_and_whitespace_only_preserves_existing() {
        let dir = tempfile::tempdir().unwrap();
        let service = Dingtalk::open(dir.path()).unwrap();
        let url = make_url("https", DINGTALK_HOST, "/robot/send?access_token=tok123");

        let saved = service
            .save(update(&service, &url, "  SECtrimmed123  "))
            .unwrap();
        assert!(saved.secret_configured);
        assert_eq!(service.state.lock().unwrap().config.secret, "SECtrimmed123");

        let kept = service.save(update(&service, "", "   ")).unwrap();
        assert!(kept.secret_configured);
        assert_eq!(service.state.lock().unwrap().config.secret, "SECtrimmed123");
    }

    #[test]
    fn bypass_proxy_defaults_to_true_and_round_trips_explicit_false() {
        // Legacy config without bypass_proxy defaults to true (direct connect).
        let legacy_raw = serde_json::json!({
            "enabled": true,
            "url": make_url("https", DINGTALK_HOST, "/robot/send?access_token=tok123"),
        })
        .to_string();
        let legacy: Config = serde_json::from_str(&legacy_raw).unwrap();
        assert!(legacy.bypass_proxy);

        // Default Config also sets bypass_proxy = true.
        assert!(Config::default().bypass_proxy);

        // Explicit false deserializes and round-trips through save/reload/view.
        let dir = tempfile::tempdir().unwrap();
        let service = Dingtalk::open(dir.path()).unwrap();
        assert!(service.view().bypass_proxy);

        let url = make_url("https", DINGTALK_HOST, "/robot/send?access_token=tok123");
        let mut u = update(&service, &url, "");
        u.bypass_proxy = false;
        let view = service.save(u).unwrap();
        assert!(!view.bypass_proxy);

        let reloaded = Dingtalk::open(dir.path()).unwrap();
        assert!(!reloaded.view().bypass_proxy);

        // When bypass_proxy is true, client() ignores an invalid proxy URL completely.
        assert!(reloaded.client("not-a-valid-proxy://:::", true).is_ok());
        // When bypass_proxy is false, client() attempts to apply the configured proxy.
        assert_eq!(
            reloaded
                .client("not-a-valid-proxy://:::", false)
                .unwrap_err(),
            DingtalkError::Delivery
        );
    }

    #[test]
    fn normalize_url_strips_existing_timestamp_and_sign_before_resigning() {
        let signed_input = make_url(
            "https",
            DINGTALK_HOST,
            "/robot/send?timestamp=111&access_token=tok123&sign=old%2Fsig%3D",
        );
        let normalized = normalize_url(&signed_input).unwrap();
        let resigned = build_request_url(&normalized, "SECnew", 1700000000000).unwrap();
        let parsed = url::Url::parse(&resigned).unwrap();
        let keys: Vec<_> = parsed.query_pairs().map(|(k, _)| k.into_owned()).collect();
        assert_eq!(
            keys.iter().filter(|k| k.as_str() == "access_token").count(),
            1
        );
        assert_eq!(keys.iter().filter(|k| k.as_str() == "timestamp").count(), 1);
        assert_eq!(keys.iter().filter(|k| k.as_str() == "sign").count(), 1);
    }

    #[test]
    fn strict_response_validation_requires_json_errcode_zero() {
        assert_eq!(
            check_dingtalk_response(reqwest::StatusCode::OK, br#"{"errcode":0,"errmsg":"ok"}"#),
            Ok(())
        );
        for (status, body) in [
            (
                reqwest::StatusCode::OK,
                br#"{"errcode":310000,"errmsg":"sign not match"}"#.as_slice(),
            ),
            (reqwest::StatusCode::OK, br#"{"errmsg":"ok"}"#.as_slice()),
            (
                reqwest::StatusCode::OK,
                br#"{"errcode":"0","errmsg":"ok"}"#.as_slice(),
            ),
            (
                reqwest::StatusCode::OK,
                br#"<html><body>502 Bad Gateway</body></html>"#.as_slice(),
            ),
            (reqwest::StatusCode::OK, b"".as_slice()),
            (
                reqwest::StatusCode::INTERNAL_SERVER_ERROR,
                br#"{"errcode":0}"#.as_slice(),
            ),
        ] {
            assert_eq!(
                check_dingtalk_response(status, body),
                Err(DingtalkError::Delivery)
            );
        }
    }

    #[tokio::test]
    async fn delivers_signed_markdown_claim_and_rejects_bad_errcode() {
        let server = MockServer::start().await;
        let dir = tempfile::tempdir().unwrap();
        let mut service = Dingtalk::open(dir.path()).unwrap();
        service.allow_local_http();
        let base_url = format!("{}/robot/send?access_token=testtoken", server.uri());
        service
            .save(update(&service, &base_url, "SECtest"))
            .unwrap();

        Mock::given(method("POST"))
            .and(path("/robot/send"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"errcode": 0, "errmsg": "ok"})),
            )
            .expect(1)
            .mount(&server)
            .await;

        service
            .send_claim(
                &claim(&service),
                Some("Alice"),
                "",
                &CancellationToken::new(),
            )
            .await
            .unwrap();

        let requests = server.received_requests().await.unwrap();
        let req_url = &requests[0].url;
        let query: std::collections::HashMap<_, _> = req_url.query_pairs().into_owned().collect();
        assert_eq!(
            query.get("access_token").map(String::as_str),
            Some("testtoken")
        );
        assert!(query.contains_key("timestamp"));
        assert!(query.contains_key("sign"));
        let body: Value = serde_json::from_slice(&requests[0].body).unwrap();
        assert_eq!(body["msgtype"], "markdown");
        assert_eq!(body["markdown"]["title"], "Drop claimed");
        assert!(!service.failed.load(std::sync::atomic::Ordering::SeqCst));

        // Non-zero errcode on HTTP 200 must fail
        server.reset().await;
        Mock::given(method("POST"))
            .and(path("/robot/send"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"errcode": 310000, "errmsg": "sign not match"})),
            )
            .expect(1)
            .mount(&server)
            .await;
        service.state.lock().unwrap().next_send = Instant::now();
        assert_eq!(
            service.send_test("", &CancellationToken::new()).await,
            Err(DingtalkError::Delivery)
        );
        // send() must not set failed directly; report_dingtalk() owns alert state.
        assert!(!service.failed.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[tokio::test]
    async fn report_dingtalk_manages_failed_state_and_records_activity() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _rx) = crate::app::Application::open(dir.path().to_path_buf()).unwrap();
        assert!(
            !app.dingtalk
                .failed
                .load(std::sync::atomic::Ordering::SeqCst)
        );

        crate::notifications::report_dingtalk(&app, Err(DingtalkError::Delivery)).await;
        assert!(
            app.dingtalk
                .failed
                .load(std::sync::atomic::Ordering::SeqCst)
        );
        assert!(
            app.snapshot
                .read()
                .await
                .activity
                .iter()
                .any(|e| e.code == "gui.backend.dingtalk_delivery_failed" && !e.recovered)
        );

        crate::notifications::report_dingtalk(&app, Ok(())).await;
        assert!(
            !app.dingtalk
                .failed
                .load(std::sync::atomic::Ordering::SeqCst)
        );
        assert!(
            app.snapshot
                .read()
                .await
                .activity
                .iter()
                .any(|e| e.code == "gui.backend.dingtalk_delivery_failed" && e.recovered)
        );
    }
}
