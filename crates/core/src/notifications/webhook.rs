#![forbid(unsafe_code)]

//! Outbound webhook notifications for claimed drops.
//!
//! The webhook URL is a secret: it is only ever used as a request target and
//! is never included in error messages, activity events, or the public view.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{sync::Semaphore, time::Instant};
use tokio_util::sync::CancellationToken;

use crate::{
    random_hex,
    store::{atomic_json, read_json},
};

static DISCORD_WEBHOOK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^https://(?:(?:canary|ptb)\.)?discord(?:app)?\.com/api/webhooks/[0-9]{1,30}/[A-Za-z0-9_-]{1,200}$",
    )
    .expect("valid Discord webhook pattern")
});

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WebhookKind {
    #[default]
    Discord,
    Generic,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct WebhookView {
    pub enabled: bool,
    pub kind: WebhookKind,
    pub include_image: bool,
    pub notification_accounts: Option<Vec<u64>>,
    pub url_configured: bool,
    pub url_hint: String,
    pub revision: String,
    pub unreadable: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebhookUpdate {
    pub revision: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub kind: WebhookKind,
    #[serde(default)]
    pub include_image: bool,
    #[serde(default)]
    pub notification_accounts: Option<Vec<u64>>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub remove: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WebhookError {
    #[error("webhook_invalid")]
    Invalid,
    #[error("settings_conflict")]
    Conflict,
    #[error("webhook_storage")]
    Storage,
    #[error("webhook_disabled")]
    Disabled,
    #[error("webhook_busy")]
    Busy,
    #[error("webhook_failed")]
    Delivery,
    #[error("webhook_cancelled")]
    Cancelled,
}

impl WebhookError {
    pub fn code(self) -> &'static str {
        match self {
            Self::Invalid => "webhook_invalid",
            Self::Conflict => "settings_conflict",
            Self::Storage => "webhook_storage",
            Self::Disabled => "webhook_disabled",
            Self::Busy => "webhook_busy",
            Self::Delivery => "webhook_failed",
            Self::Cancelled => "webhook_cancelled",
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Config {
    enabled: bool,
    #[serde(default)]
    kind: WebhookKind,
    url: String,
    #[serde(default = "default_true")]
    include_image: bool,
    #[serde(default)]
    notification_accounts: Option<Vec<u64>>,
}

impl Config {
    fn valid(&self) -> bool {
        self.url.len() <= 2048
            && !self.url.chars().any(char::is_control)
            && self.notification_accounts.as_ref().is_none_or(|accounts| {
                // Bound native selection payloads independently of the installation's account count.
                accounts.len() <= 1024 * 1024 / size_of::<u64>()
                    && accounts.iter().all(|id| *id > 0)
            })
            && (!self.enabled || !self.url.is_empty())
            && match self.kind {
                WebhookKind::Discord if !self.url.is_empty() => DISCORD_WEBHOOK.is_match(&self.url),
                WebhookKind::Generic if !self.url.is_empty() => {
                    !self.url.contains(":///")
                        && url::Url::parse(&self.url).is_ok_and(|url| {
                            matches!(url.scheme(), "http" | "https")
                                && url.host_str().is_some_and(|h| !h.is_empty())
                                && url.username().is_empty()
                                && url.password().is_none()
                        })
                }
                _ => true,
            }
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

// A saved webhook is an outbound request target; production never targets the
// local machine. Tests opt in to loopback endpoints (wiremock) through
// Webhook::allow_local_http.
fn production_url_ok(url: &str) -> bool {
    url.is_empty()
        || url::Url::parse(url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .is_none_or(|host| !is_loopback(&host))
}

fn mask_url(kind: WebhookKind, url: &str) -> String {
    if url.is_empty() {
        return String::new();
    }
    let Ok(parsed) = url::Url::parse(url) else {
        return String::new();
    };
    let Some(host) = parsed.host_str() else {
        return String::new();
    };
    // Only the tail of the path is shown. Query strings and fragments are
    // dropped because they may carry bearer tokens.
    let tail: String = parsed
        .path()
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let scheme = match kind {
        WebhookKind::Discord => "https",
        WebhookKind::Generic => parsed.scheme(),
    };
    format!("{scheme}://{host}/...{tail}")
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

fn discord_text(value: &str) -> String {
    escape_markdown(value)
        .replace("@everyone", "@\u{200b}everyone")
        .replace("@here", "@\u{200b}here")
        .replace("<@", "<@\u{200b}")
}

// Discord caps embed field values at 1024 characters. Escape first, then
// truncate on a char boundary without ever leaving a dangling escape backslash.
fn discord_field(value: &str) -> String {
    let escaped = discord_text(value);
    if escaped.chars().count() <= 1024 {
        return escaped;
    }
    let mut out: String = escaped.chars().take(1023).collect();
    while out.ends_with('\\') {
        out.pop();
    }
    out.push('…');
    out
}

fn claim_body(config: &Config, claim: &super::Claim, account_name: Option<&str>) -> Value {
    match config.kind {
        WebhookKind::Discord => {
            let mut fields = vec![
                json!({"name":"Game","value":discord_field(&claim.game),"inline":true}),
                json!({"name":"Campaign","value":discord_field(&claim.campaign),"inline":true}),
                json!({"name":"Reward","value":discord_field(&claim.reward),"inline":false}),
            ];
            if let Some(name) = account_name {
                fields.push(json!({"name":"Account","value":discord_field(name),"inline":true}));
            }
            let mut embed = json!({
                "title":"Drop claimed",
                "color":0x9146FFu32,
                "fields":fields,
                "footer":{"text":"Twitch Drops Miner"},
            });
            if config.include_image
                && let Some(image) = super::preview_url(&claim.image_url)
            {
                embed["image"] = json!({"url":image});
            }
            json!({"embeds":[embed],"allowed_mentions":{"parse":[]}})
        }
        WebhookKind::Generic => json!({
            "event":"drop_claimed",
            "timestamp":chrono::Utc::now().to_rfc3339(),
            "account":claim.account,
            "game":&claim.game,
            "campaign":&claim.campaign,
            "reward":&claim.reward,
            "drop_id":&claim.drop_id,
            "image_url":config.include_image.then(|| super::preview_url(&claim.image_url)).flatten(),
        }),
    }
}

fn test_body(kind: WebhookKind) -> Value {
    match kind {
        WebhookKind::Discord => json!({
            "embeds":[{
                "title":"Webhook connection test",
                "description":"You will receive notifications here when drops are claimed.",
                "color":0x9146FFu32,
                "footer":{"text":"Twitch Drops Miner"},
            }],
            "allowed_mentions":{"parse":[]},
        }),
        WebhookKind::Generic => json!({
            "event":"test",
            "timestamp":chrono::Utc::now().to_rfc3339(),
            "message":"Twitch Drops Miner test notification",
        }),
    }
}

async fn retry_delay(kind: WebhookKind, mut response: reqwest::Response) -> u64 {
    if let Some(header) = response.headers().get(reqwest::header::RETRY_AFTER)
        && let Ok(text) = header.to_str()
        && let Ok(seconds) = text.trim().parse::<u64>()
        && (1..=30).contains(&seconds)
    {
        return seconds;
    }
    if kind == WebhookKind::Discord {
        let mut body = Vec::new();
        while let Ok(Some(chunk)) = response.chunk().await {
            if body.len() + chunk.len() > 8192 {
                break;
            }
            body.extend_from_slice(&chunk);
        }
        if let Ok(value) = serde_json::from_slice::<Value>(&body)
            && let Some(seconds) = value.get("retry_after").and_then(Value::as_f64)
            && seconds.is_finite()
        {
            let seconds = seconds.ceil() as u64;
            if (1..=30).contains(&seconds) {
                return seconds;
            }
        }
    }
    2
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

pub struct Webhook {
    path: PathBuf,
    state: Mutex<State>,
    pub(crate) writes: Arc<Semaphore>,
    delivery: Semaphore,
    client: Mutex<Option<(String, reqwest::Client)>>,
    pub(crate) failed: AtomicBool,
    allow_test_url: bool,
}

impl Webhook {
    pub fn open(directory: &Path) -> anyhow::Result<Self> {
        let path = directory.join("webhook.json");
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

    pub fn view(&self) -> WebhookView {
        let state = self.state.lock().unwrap();
        WebhookView {
            enabled: state.config.enabled,
            kind: state.config.kind,
            include_image: state.config.include_image,
            notification_accounts: state.config.notification_accounts.clone(),
            url_configured: !state.config.url.is_empty(),
            url_hint: mask_url(state.config.kind, &state.config.url),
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

    pub(crate) fn save(&self, update: WebhookUpdate) -> Result<WebhookView, WebhookError> {
        let state = self.state.lock().unwrap();
        if update.revision != state.revision {
            return Err(WebhookError::Conflict);
        }
        if self.unreadable(&state) {
            return Err(WebhookError::Storage);
        }
        let config = if update.remove {
            Config::default()
        } else {
            Config {
                enabled: update.enabled,
                kind: update.kind,
                include_image: update.include_image,
                notification_accounts: update.notification_accounts.map(|mut accounts| {
                    accounts.sort_unstable();
                    accounts.dedup();
                    accounts
                }),
                url: if update.url.trim().is_empty() {
                    state.config.url.clone()
                } else {
                    update.url.trim().to_owned()
                },
            }
        };
        if !config.valid() || (!self.allow_test_url && !production_url_ok(&config.url)) {
            return Err(WebhookError::Invalid);
        }
        let revision = random_hex::<16>().map_err(|_| WebhookError::Storage)?;
        drop(state);
        atomic_json(&self.path, &config).map_err(|_| WebhookError::Storage)?;
        let mut state = self.state.lock().unwrap();
        state.cancel.cancel();
        state.cancel = CancellationToken::new();
        state.epoch = state.epoch.wrapping_add(1);
        state.config = config;
        state.revision = revision;
        drop(state);
        Ok(self.view())
    }

    fn client(&self, proxy: &str) -> Result<reqwest::Client, WebhookError> {
        let mut cached = self.client.lock().unwrap();
        if let Some((saved, client)) = &*cached
            && saved == proxy
        {
            return Ok(client.clone());
        }
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15));
        if !proxy.is_empty() {
            builder =
                builder.proxy(reqwest::Proxy::all(proxy).map_err(|_| WebhookError::Delivery)?);
        }
        let client = builder.build().map_err(|_| WebhookError::Delivery)?;
        *cached = Some((proxy.to_owned(), client.clone()));
        Ok(client)
    }

    async fn send(
        &self,
        epoch: u64,
        proxy: &str,
        shutdown: &CancellationToken,
        kind: SendKind<'_>,
    ) -> Result<(), WebhookError> {
        if self.delivery.is_closed() {
            return Err(WebhookError::Disabled);
        }
        let (config, cancel) = {
            let state = self.state.lock().unwrap();
            if state.epoch != epoch {
                return Err(WebhookError::Cancelled);
            }
            if self.unreadable(&state) {
                return Err(WebhookError::Storage);
            }
            if !state.config.enabled
                || (!self.allow_test_url && !production_url_ok(&state.config.url))
            {
                return Err(WebhookError::Disabled);
            }
            if let SendKind::Claim(claim, _) = &kind
                && !state
                    .config
                    .notification_accounts
                    .as_ref()
                    .is_none_or(|accounts| accounts.contains(&claim.account))
            {
                return Err(WebhookError::Disabled);
            }
            (state.config.clone(), state.cancel.clone())
        };
        let operation = async {
            let _permit = if matches!(&kind, SendKind::Test) {
                self.delivery
                    .try_acquire()
                    .map_err(|_| WebhookError::Busy)?
            } else {
                self.delivery
                    .acquire()
                    .await
                    .map_err(|_| WebhookError::Cancelled)?
            };
            let next = self.state.lock().unwrap().next_send;
            tokio::time::sleep_until(next).await;
            {
                let state = self.state.lock().unwrap();
                if state.epoch != epoch || self.unreadable(&state) || !state.config.enabled {
                    return Err(WebhookError::Cancelled);
                }
            }
            let client = self.client(proxy)?;
            let body = match kind {
                SendKind::Claim(claim, name) => claim_body(&config, claim, name),
                SendKind::Test => test_body(config.kind),
            };
            for attempt in 0..2 {
                self.state.lock().unwrap().next_send = Instant::now() + Duration::from_secs(2);
                // The URL carries a webhook token: never format transport errors or bodies.
                let response = client
                    .post(config.url.as_str())
                    .json(&body)
                    .send()
                    .await
                    .map_err(|_| WebhookError::Delivery)?;
                if response.status().is_success() {
                    return Ok(());
                }
                if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS && attempt == 0 {
                    let delay = retry_delay(config.kind, response).await;
                    tokio::time::sleep(Duration::from_secs(delay)).await;
                    continue;
                }
                return Err(WebhookError::Delivery);
            }
            Err(WebhookError::Delivery)
        };
        let result = tokio::select! { biased;
            _ = shutdown.cancelled() => Err(WebhookError::Cancelled),
            _ = cancel.cancelled() => Err(WebhookError::Cancelled),
            outcome = tokio::time::timeout(Duration::from_secs(55), operation) => {
                outcome.unwrap_or(Err(WebhookError::Delivery))
            }
        };
        match result {
            Ok(()) => self.failed.store(false, Ordering::SeqCst),
            Err(WebhookError::Delivery) => self.failed.store(true, Ordering::SeqCst),
            Err(_) => {}
        }
        result
    }

    pub async fn send_claim(
        &self,
        claim: &super::Claim,
        account_name: Option<&str>,
        proxy: &str,
        shutdown: &CancellationToken,
    ) -> Result<(), WebhookError> {
        tokio::select! { biased;
            _ = claim.cancel.cancelled() => Err(WebhookError::Cancelled),
            result = self.send(claim.webhook_epoch, proxy, shutdown, SendKind::Claim(claim, account_name)) => result,
        }
    }

    pub async fn send_test(
        &self,
        proxy: &str,
        shutdown: &CancellationToken,
    ) -> Result<(), WebhookError> {
        self.send(self.epoch(), proxy, shutdown, SendKind::Test)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    fn config(kind: WebhookKind, url: &str) -> Config {
        Config {
            enabled: true,
            kind,
            url: url.into(),
            include_image: true,
            notification_accounts: None,
        }
    }

    fn claim(service: &Webhook) -> crate::notifications::Claim {
        crate::notifications::Claim {
            cancel: CancellationToken::new(),
            account: 1,
            drop_id: "drop-1".into(),
            game: "Game".into(),
            campaign: "Campaign".into(),
            reward: "Reward".into(),
            image_url: String::new(),
            epoch: 0,
            webhook_epoch: service.epoch(),
            dingtalk_epoch: 0,
        }
    }

    fn update(service: &Webhook, kind: WebhookKind, url: &str) -> WebhookUpdate {
        WebhookUpdate {
            revision: service.view().revision,
            enabled: true,
            kind,
            include_image: false,
            notification_accounts: None,
            url: url.into(),
            remove: false,
        }
    }

    #[test]
    fn discord_urls_only_accept_official_webhook_endpoints() {
        for url in [
            "https://discord.com/api/webhooks/123/abcDEF-_123",
            "https://discordapp.com/api/webhooks/123/abcDEF-_123",
            "https://ptb.discord.com/api/webhooks/123/abcDEF-_123",
            "https://canary.discord.com/api/webhooks/123/abcDEF-_123",
        ] {
            assert!(config(WebhookKind::Discord, url).valid(), "{url}");
        }
        for url in [
            "http://discord.com/api/webhooks/123/abc",
            "https://discord.com.evil/api/webhooks/123/abc",
            "https://discord.com/api/webhooks/123",
            "https://discord.com/api/webhooks/123/abc!",
            "https://example.com/api/webhooks/123/abc",
        ] {
            assert!(!config(WebhookKind::Discord, url).valid(), "{url}");
        }
    }

    #[test]
    fn generic_urls_accept_lan_http_and_reject_credentials_or_foreign_schemes() {
        for url in [
            "http://192.168.1.10:8080/hook",
            "https://lan.local/hook",
            "http://127.0.0.1:1234/hook",
        ] {
            assert!(config(WebhookKind::Generic, url).valid(), "{url}");
        }
        for url in [
            "ftp://example.com/hook",
            "https://user:secret@example.com/hook",
            "https:///hook",
            "http://example.com/\n",
        ] {
            assert!(!config(WebhookKind::Generic, url).valid(), "{url}");
        }
        let mut bounded = config(WebhookKind::Generic, "https://example.com/hook");
        bounded.notification_accounts = Some(vec![0]);
        assert!(!bounded.valid());
        bounded.notification_accounts = Some(vec![1, 2]);
        assert!(bounded.valid());
        bounded.url = "x".repeat(2049);
        assert!(!bounded.valid());
    }

    #[test]
    fn markdown_and_mentions_are_escaped_and_fields_bounded() {
        assert_eq!(
            discord_text("a*b_c~d|e`f[g](h)\\i"),
            "a\\*b\\_c\\~d\\|e\\`f\\[g\\]\\(h\\)\\\\i"
        );
        assert_eq!(
            discord_text("hi @everyone @here <@123>"),
            "hi @\u{200b}everyone @\u{200b}here <@\u{200b}123>"
        );
        for long in ["x".repeat(2000), "🦀".repeat(2000), "*".repeat(2000)] {
            let field = discord_field(&long);
            assert!(field.chars().count() <= 1024);
            assert!(field.ends_with('…'));
            assert!(!field.ends_with('\\'));
        }
    }

    #[test]
    fn view_masks_url_without_exposing_the_token_and_survives_reload() {
        let dir = tempfile::tempdir().unwrap();
        let service = Webhook::open(dir.path()).unwrap();
        let url = "https://discord.com/api/webhooks/123/SECRET_TOKEN_ABC";
        let view = service
            .save(update(&service, WebhookKind::Discord, url))
            .unwrap();
        assert!(view.url_configured);
        assert_eq!(view.url_hint, "https://discord.com/..._ABC");
        assert!(!view.url_hint.contains("SECRET_TOKEN"));
        assert!(
            !serde_json::to_string(&view)
                .unwrap()
                .contains("SECRET_TOKEN")
        );
        let reloaded = Webhook::open(dir.path()).unwrap();
        assert_eq!(reloaded.view().url_hint, view.url_hint);
        assert!(reloaded.view().enabled);
    }

    #[test]
    fn stale_revision_and_invalid_updates_do_not_change_saved_settings() {
        let dir = tempfile::tempdir().unwrap();
        let service = Webhook::open(dir.path()).unwrap();
        let mut stale = update(
            &service,
            WebhookKind::Discord,
            "https://discord.com/api/webhooks/1/a",
        );
        stale.revision = "stale".into();
        assert_eq!(service.save(stale), Err(WebhookError::Conflict));
        let invalid = update(&service, WebhookKind::Discord, "https://example.com/hook");
        assert_eq!(service.save(invalid), Err(WebhookError::Invalid));
        assert!(!service.view().enabled);
        assert!(!service.view().url_configured);
        assert!(!dir.path().join("webhook.json").exists());
    }

    #[tokio::test]
    async fn discord_delivers_embeds_and_retries_a_rate_limited_response() {
        let server = MockServer::start().await;
        let dir = tempfile::tempdir().unwrap();
        let mut service = Webhook::open(dir.path()).unwrap();
        service.allow_local_http();
        {
            let mut state = service.state.lock().unwrap();
            state.config = config(WebhookKind::Discord, &format!("{}/webhook", server.uri()));
        }
        Mock::given(method("POST"))
            .and(path("/webhook"))
            .respond_with(ResponseTemplate::new(204))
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
        let body: Value = serde_json::from_slice(&requests[0].body).unwrap();
        assert_eq!(body["embeds"][0]["title"], "Drop claimed");
        assert_eq!(body["embeds"][0]["color"], 0x9146FFu64);
        assert_eq!(body["embeds"][0]["fields"][0]["name"], "Game");
        assert_eq!(body["embeds"][0]["fields"][1]["name"], "Campaign");
        assert_eq!(body["embeds"][0]["fields"][2]["name"], "Reward");
        assert_eq!(body["embeds"][0]["fields"][3]["name"], "Account");
        assert_eq!(body["embeds"][0]["footer"]["text"], "Twitch Drops Miner");
        assert_eq!(body["allowed_mentions"]["parse"], json!([]));
        assert!(!service.failed.load(Ordering::SeqCst));

        server.reset().await;
        Mock::given(method("POST"))
            .and(path("/webhook"))
            .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "1"))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/webhook"))
            .respond_with(ResponseTemplate::new(204))
            .with_priority(10)
            .mount(&server)
            .await;
        service.state.lock().unwrap().next_send = Instant::now();
        service
            .send_claim(&claim(&service), None, "", &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn generic_delivers_event_json_and_a_test_payload() {
        let server = MockServer::start().await;
        let dir = tempfile::tempdir().unwrap();
        let mut service = Webhook::open(dir.path()).unwrap();
        service.allow_local_http();
        service
            .save(update(&service, WebhookKind::Generic, &server.uri()))
            .unwrap();
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200))
            .expect(2)
            .mount(&server)
            .await;
        service
            .send_claim(&claim(&service), None, "", &CancellationToken::new())
            .await
            .unwrap();
        service.state.lock().unwrap().next_send = Instant::now();
        service
            .send_test("", &CancellationToken::new())
            .await
            .unwrap();
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 2);
        let body: Value = serde_json::from_slice(&requests[0].body).unwrap();
        assert_eq!(body["event"], "drop_claimed");
        assert_eq!(body["account"], 1);
        assert_eq!(body["game"], "Game");
        assert_eq!(body["campaign"], "Campaign");
        assert_eq!(body["reward"], "Reward");
        assert_eq!(body["drop_id"], "drop-1");
        assert!(body["timestamp"].as_str().is_some());
        assert!(body["image_url"].is_null());
        let test: Value = serde_json::from_slice(&requests[1].body).unwrap();
        assert_eq!(test["event"], "test");
        assert_eq!(test["message"], "Twitch Drops Miner test notification");
        assert!(test["timestamp"].as_str().is_some());
    }

    #[tokio::test]
    async fn account_selection_filters_claims_without_disabling_test_messages() {
        let server = MockServer::start().await;
        let dir = tempfile::tempdir().unwrap();
        let mut service = Webhook::open(dir.path()).unwrap();
        service.allow_local_http();
        let mut setting = update(&service, WebhookKind::Generic, &server.uri());
        setting.notification_accounts = Some(vec![2]);
        service.save(setting).unwrap();
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(204))
            .expect(2)
            .mount(&server)
            .await;
        let mut other = claim(&service);
        assert_eq!(
            service
                .send_claim(&other, None, "", &CancellationToken::new())
                .await,
            Err(WebhookError::Disabled)
        );
        other.account = 2;
        service.state.lock().unwrap().next_send = Instant::now();
        service
            .send_claim(&other, None, "", &CancellationToken::new())
            .await
            .unwrap();
        service.state.lock().unwrap().next_send = Instant::now();
        service
            .send_test("", &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn cancelled_claims_are_rejected_before_delivery() {
        let server = MockServer::start().await;
        let dir = tempfile::tempdir().unwrap();
        let mut service = Webhook::open(dir.path()).unwrap();
        service.allow_local_http();
        {
            let mut state = service.state.lock().unwrap();
            state.config = config(WebhookKind::Discord, &format!("{}/webhook", server.uri()));
        }
        let cancel = CancellationToken::new();
        cancel.cancel();
        let mut event = claim(&service);
        event.cancel = cancel;
        assert_eq!(
            service
                .send_claim(&event, None, "", &CancellationToken::new())
                .await,
            Err(WebhookError::Cancelled)
        );
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}
