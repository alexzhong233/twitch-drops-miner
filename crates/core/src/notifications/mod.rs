use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tokio::{
    sync::{Semaphore, broadcast},
    time::Instant,
};
use tokio_util::sync::CancellationToken;

use crate::{
    app::{
        Application, Notification,
        activity::{ActivityEvent, Category, Severity},
    },
    random_hex,
    store::{atomic_json, read_json},
};

mod control;
pub mod dingtalk;
pub mod webhook;

pub use dingtalk::{Dingtalk, DingtalkError, DingtalkUpdate, DingtalkView};
pub use webhook::{Webhook, WebhookError, WebhookKind, WebhookUpdate, WebhookView};

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Config {
    enabled: bool,
    #[serde(default)]
    remote_control: bool,
    #[serde(default)]
    include_image: bool,
    #[serde(default)]
    notification_accounts: Option<Vec<u64>>,
    token: String,
    chat_id: String,
}

#[derive(Clone, Serialize)]
pub struct View {
    pub enabled: bool,
    pub remote_control: bool,
    pub include_image: bool,
    pub notification_accounts: Option<Vec<u64>>,
    pub token_configured: bool,
    pub chat_id: String,
    pub revision: String,
    pub unreadable: bool,
}

#[derive(Clone, Serialize)]
pub struct Bot {
    pub name: String,
    pub username: String,
}

#[derive(Serialize)]
pub struct BotView {
    pub revision: String,
    pub bot: Option<Bot>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Update {
    pub revision: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub remote_control: bool,
    #[serde(default)]
    pub include_image: bool,
    #[serde(default)]
    pub notification_accounts: Option<Vec<u64>>,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub chat_id: String,
    #[serde(default)]
    pub remove: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("telegram_invalid")]
    Invalid,
    #[error("telegram_private_chat")]
    PrivateChat,
    #[error("settings_conflict")]
    Conflict,
    #[error("telegram_storage")]
    Storage,
    #[error("telegram_disabled")]
    Disabled,
    #[error("telegram_busy")]
    Busy,
    #[error("telegram_token")]
    Token,
    #[error("telegram_chat")]
    Chat,
    #[error("telegram_failed")]
    Delivery,
    #[error("telegram_failed")]
    Oversized,
    #[error("telegram_cancelled")]
    Cancelled,
}

impl Error {
    pub fn code(self) -> &'static str {
        match self {
            Self::Invalid => "telegram_invalid",
            Self::PrivateChat => "telegram_private_chat",
            Self::Conflict => "settings_conflict",
            Self::Storage => "telegram_storage",
            Self::Disabled => "telegram_disabled",
            Self::Busy => "telegram_busy",
            Self::Token => "telegram_token",
            Self::Chat => "telegram_chat",
            Self::Delivery | Self::Oversized => "telegram_failed",
            Self::Cancelled => "telegram_cancelled",
        }
    }
}

#[derive(Clone)]
pub struct Claim {
    pub cancel: CancellationToken,
    pub account: u64,
    pub drop_id: String,
    pub game: String,
    pub campaign: String,
    pub reward: String,
    pub image_url: String,
    pub epoch: u64,
    pub webhook_epoch: u64,
    pub dingtalk_epoch: u64,
}

impl Claim {
    fn message(&self) -> String {
        format!(
            "Drop claimed\n<b>{}</b> — {}\nReward: <b>{}</b>",
            html(&self.game),
            html(&self.campaign),
            html(&self.reward)
        )
    }
}

fn html(value: &str) -> String {
    // Bound names before escaping so truncation cannot split HTML tags or entities.
    value
        .chars()
        .take(480)
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MessageKind<'a> {
    Claim,
    Test,
    Reply,
    Keyboard(&'a serde_json::Value),
}

struct State {
    config: Config,
    revision: String,
    unreadable: bool,
    epoch: u64,
    cancel: CancellationToken,
    next_send: Instant,
    bot: Option<Bot>,
}

pub struct Telegram {
    path: PathBuf,
    state: Mutex<State>,
    writes: Arc<Semaphore>,
    delivery: Semaphore,
    lookup: Semaphore,
    client: Mutex<Option<(String, reqwest::Client)>>,
    endpoint: String,
    failed: AtomicBool,
}

impl Config {
    fn valid(&self) -> bool {
        let token = self.token.is_empty()
            || self.token.split_once(':').is_some_and(|(id, secret)| {
                !id.is_empty()
                    && id.bytes().all(|c| c.is_ascii_digit())
                    && !secret.is_empty()
                    && secret
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
            });
        let chat = self.chat_id.is_empty() || self.chat_id.parse::<i64>().is_ok_and(|id| id != 0);
        self.token.len() <= 256
            && self.chat_id.len() <= 24
            && self.notification_accounts.as_ref().is_none_or(|accounts| {
                // Bound native selection payloads independently of the installation's account count.
                accounts.len() <= 1024 * 1024 / size_of::<u64>()
                    && accounts.iter().all(|id| *id > 0)
            })
            && token
            && chat
            && (!(self.enabled || self.remote_control)
                || (!self.token.is_empty() && !self.chat_id.is_empty()))
            && (!self.remote_control || self.chat_id.parse::<i64>().is_ok_and(|id| id > 0))
    }
}

pub(super) fn preview_url(image: &str) -> Option<String> {
    if image.len() > 2048 {
        return None;
    }
    let url = url::Url::parse(image).ok()?;
    (url.scheme() == "https"
        && url.host_str() == Some("static-cdn.jtvnw.net")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.query().is_none()
        && url.fragment().is_none())
    .then(|| url.to_string())
}

impl Telegram {
    pub fn open(directory: &std::path::Path) -> anyhow::Result<Self> {
        let path = directory.join("telegram.json");
        let loaded = read_json::<Config>(&path);
        let (config, unreadable) = match loaded {
            Ok(Some(config)) if config.valid() => (config, false),
            Ok(None) => (Config::default(), false),
            _ => (Config::default(), true),
        };
        Ok(Self {
            path,
            state: Mutex::new(State {
                config,
                revision: random_hex::<16>()?,
                unreadable,
                epoch: 0,
                cancel: CancellationToken::new(),
                next_send: Instant::now(),
                bot: None,
            }),
            writes: Arc::new(Semaphore::new(1)),
            delivery: Semaphore::new(1),
            lookup: Semaphore::new(1),
            client: Mutex::new(None),
            endpoint: "https://api.telegram.org".into(),
            failed: AtomicBool::new(false),
        })
    }

    pub fn view(&self) -> View {
        let state = self.state.lock().unwrap();
        View {
            enabled: state.config.enabled,
            remote_control: state.config.remote_control,
            include_image: state.config.include_image,
            notification_accounts: state.config.notification_accounts.clone(),
            token_configured: !state.config.token.is_empty(),
            chat_id: state.config.chat_id.clone(),
            revision: state.revision.clone(),
            unreadable: state.unreadable,
        }
    }

    fn claim_enabled(&self, account: u64) -> bool {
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

    #[cfg(any(test, feature = "dashboard-fixture"))]
    pub fn disable_for_fixture(&self) {
        self.delivery.close();
        self.lookup.close();
        self.cancel_pending();
    }

    pub fn cancel_pending(&self) {
        let mut state = self.state.lock().unwrap();
        state.cancel.cancel();
        state.cancel = CancellationToken::new();
        state.epoch = state.epoch.wrapping_add(1);
    }

    fn save(&self, update: Update) -> Result<View, Error> {
        let state = self.state.lock().unwrap();
        if update.revision != state.revision {
            return Err(Error::Conflict);
        }
        if state.unreadable {
            return Err(Error::Storage);
        }
        let config = if update.remove {
            Config::default()
        } else {
            Config {
                enabled: update.enabled,
                remote_control: update.remote_control,
                include_image: update.include_image,
                notification_accounts: update.notification_accounts.map(|mut accounts| {
                    accounts.sort_unstable();
                    accounts.dedup();
                    accounts
                }),
                token: if update.token.is_empty() {
                    state.config.token.clone()
                } else {
                    update.token
                },
                chat_id: update.chat_id.trim().to_owned(),
            }
        };
        if config.remote_control && !config.chat_id.parse::<i64>().is_ok_and(|id| id > 0) {
            return Err(Error::PrivateChat);
        }
        if !config.valid() {
            return Err(Error::Invalid);
        }
        let revision = random_hex::<16>().map_err(|_| Error::Storage)?;
        drop(state);
        atomic_json(&self.path, &config).map_err(|_| Error::Storage)?;
        let mut state = self.state.lock().unwrap();
        state.cancel.cancel();
        state.cancel = CancellationToken::new();
        state.epoch = state.epoch.wrapping_add(1);
        state.config = config;
        state.bot = None;
        state.revision = revision;
        drop(state);
        Ok(self.view())
    }

    fn client(&self, proxy: &str) -> Result<reqwest::Client, Error> {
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
            .timeout(Duration::from_secs(10));
        if !proxy.is_empty() {
            builder = builder.proxy(reqwest::Proxy::all(proxy).map_err(|_| Error::Delivery)?);
        }
        let client = builder.build().map_err(|_| Error::Delivery)?;
        *cached = Some((proxy.to_owned(), client.clone()));
        Ok(client)
    }

    async fn bot(&self, proxy: &str, shutdown: &CancellationToken) -> BotView {
        let (revision, epoch, token, cancel) = {
            let state = self.state.lock().unwrap();
            (
                state.revision.clone(),
                state.epoch,
                state.config.token.clone(),
                state.cancel.clone(),
            )
        };
        let lookup = async {
            if token.is_empty() {
                return None;
            }
            let _permit = self.lookup.acquire().await.ok()?;
            {
                let state = self.state.lock().unwrap();
                if state.epoch != epoch || state.unreadable {
                    return None;
                }
                if state.bot.is_some() {
                    return state.bot.clone();
                }
            }
            let expected_id = token.split_once(':')?.0.parse::<u64>().ok()?;
            // The token is in the URL: never expose transport errors or raw responses.
            let response = self
                .client(proxy)
                .ok()?
                .get(format!("{}/bot{token}/getMe", self.endpoint))
                .send()
                .await
                .ok()?;
            if response.status() != reqwest::StatusCode::OK {
                return None;
            }
            let value = response_json(response).await.ok()?;
            let result = &value["result"];
            let name = result["first_name"].as_str()?.trim();
            let username = result["username"].as_str()?;
            if value["ok"] != true
                || result["is_bot"] != true
                || result["id"].as_u64() != Some(expected_id)
                || name.is_empty()
                || name.chars().count() > 64
                || !(5..=32).contains(&username.len())
                || !username
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_')
            {
                return None;
            }
            let bot = Bot {
                name: name.into(),
                username: username.into(),
            };
            let mut state = self.state.lock().unwrap();
            if state.epoch != epoch {
                return None;
            }
            state.bot = Some(bot.clone());
            Some(bot)
        };
        let bot = tokio::select! { biased;
            _ = shutdown.cancelled() => None,
            _ = cancel.cancelled() => None,
            value = tokio::time::timeout(Duration::from_secs(3), lookup) => value.ok().flatten(),
        };
        BotView { revision, bot }
    }

    async fn send(
        &self,
        epoch: u64,
        html: &str,
        proxy: &str,
        shutdown: &CancellationToken,
        kind: MessageKind<'_>,
        image: Option<&str>,
    ) -> Result<(), Error> {
        if self.delivery.is_closed() {
            return Err(Error::Disabled);
        }
        let (config, cancel) = {
            let state = self.state.lock().unwrap();
            if state.epoch != epoch {
                return Err(Error::Cancelled);
            }
            if state.unreadable {
                return Err(Error::Storage);
            }
            if !match kind {
                MessageKind::Claim => state.config.enabled,
                MessageKind::Reply | MessageKind::Keyboard(_) => state.config.remote_control,
                MessageKind::Test => state.config.enabled || state.config.remote_control,
            } {
                return Err(Error::Disabled);
            }
            (state.config.clone(), state.cancel.clone())
        };
        let operation = async {
            let _permit = if kind == MessageKind::Test {
                self.delivery.try_acquire().map_err(|_| Error::Busy)?
            } else {
                self.delivery
                    .acquire()
                    .await
                    .map_err(|_| Error::Cancelled)?
            };
            let next = self.state.lock().unwrap().next_send;
            tokio::time::sleep_until(next).await;
            let client = self.client(proxy)?;
            let preview = image.filter(|_| config.include_image).and_then(preview_url)
                .map(|url| serde_json::json!({"url":url, "prefer_small_media":true, "show_above_text":false}))
                .unwrap_or_else(|| serde_json::json!({"is_disabled":true}));
            for attempt in 0..2 {
                self.state.lock().unwrap().next_send = Instant::now() + Duration::from_secs(3);
                // The token is in the URL: never format reqwest errors or response bodies.
                let mut body = serde_json::json!({"chat_id":config.chat_id, "text": html, "parse_mode":"HTML", "link_preview_options":preview});
                if let MessageKind::Keyboard(markup) = kind {
                    body["reply_markup"] = markup.clone();
                }
                let response = client
                    .post(format!("{}/bot{}/sendMessage", self.endpoint, config.token))
                    .json(&body)
                    .send()
                    .await
                    .map_err(|_| Error::Delivery)?;
                let status = response.status().as_u16();
                if status == 401 {
                    return Err(Error::Token);
                }
                if matches!(status, 400 | 403) {
                    return Err(Error::Chat);
                }
                let value = response_json(response).await?;
                if status == 200 && value["ok"] == true {
                    return Ok(());
                }
                if status == 429
                    && attempt == 0
                    && let Some(delay) = value["parameters"]["retry_after"].as_u64()
                    && (1..=30).contains(&delay)
                {
                    tokio::time::sleep(Duration::from_secs(delay)).await;
                    continue;
                }
                return Err(Error::Delivery);
            }
            Err(Error::Delivery)
        };
        tokio::select! { biased;
            _ = shutdown.cancelled() => Err(Error::Cancelled),
            _ = cancel.cancelled() => Err(Error::Cancelled),
            result = tokio::time::timeout(Duration::from_secs(55), operation) => result.unwrap_or(Err(Error::Delivery)),
        }
    }
}

async fn response_json(mut response: reqwest::Response) -> Result<serde_json::Value, Error> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Error::Delivery)? {
        if body.len() + chunk.len() > 65536 {
            return Err(Error::Oversized);
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| Error::Delivery)
}

impl Application {
    pub async fn telegram_bot(&self) -> BotView {
        let proxy = self.connection_proxy().await;
        self.telegram.bot(&proxy, &self.process_cancel()).await
    }

    pub async fn save_telegram(
        self: &Arc<Self>,
        update: Update,
    ) -> Result<View, super::app::AppError> {
        let permit = self
            .telegram
            .writes
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| Error::Storage)?;
        let app = self.clone();
        self.global_writes()
            .spawn(async move {
                if app.process_cancel().is_cancelled() {
                    return Err(super::app::AppError::ShuttingDown);
                }
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    app.telegram.save(update)
                })
                .await
                .map_err(|_| Error::Storage)?
                .map_err(Into::into)
            })
            .await
            .map_err(|_| Error::Storage)?
    }

    pub async fn test_telegram(&self) -> Result<(), super::app::AppError> {
        let proxy = self.connection_proxy().await;
        let result = self
            .telegram
            .send(
                self.telegram.epoch(),
                "Drops Miner\nTest message",
                &proxy,
                &self.process_cancel(),
                MessageKind::Test,
                None,
            )
            .await;
        if result.is_ok() {
            report(self, result).await;
        }
        result.map_err(Into::into)
    }

    pub async fn save_webhook(
        self: &Arc<Self>,
        update: WebhookUpdate,
    ) -> Result<WebhookView, super::app::AppError> {
        let permit = self
            .webhook
            .writes
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| WebhookError::Storage)?;
        let app = self.clone();
        self.global_writes()
            .spawn(async move {
                if app.process_cancel().is_cancelled() {
                    return Err(super::app::AppError::ShuttingDown);
                }
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    app.webhook.save(update)
                })
                .await
                .map_err(|_| WebhookError::Storage)?
                .map_err(Into::into)
            })
            .await
            .map_err(|_| WebhookError::Storage)?
    }

    pub async fn test_webhook(&self) -> Result<(), super::app::AppError> {
        let proxy = self.connection_proxy().await;
        let result = self.webhook.send_test(&proxy, &self.process_cancel()).await;
        if result.is_ok() {
            report_webhook(self, result).await;
        }
        result.map_err(Into::into)
    }

    pub async fn save_dingtalk(
        self: &Arc<Self>,
        update: DingtalkUpdate,
    ) -> Result<DingtalkView, super::app::AppError> {
        let permit = self
            .dingtalk
            .writes
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| DingtalkError::Storage)?;
        let app = self.clone();
        self.global_writes()
            .spawn(async move {
                if app.process_cancel().is_cancelled() {
                    return Err(super::app::AppError::ShuttingDown);
                }
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    app.dingtalk.save(update)
                })
                .await
                .map_err(|_| DingtalkError::Storage)?
                .map_err(Into::into)
            })
            .await
            .map_err(|_| DingtalkError::Storage)?
    }

    pub async fn test_dingtalk(&self) -> Result<(), super::app::AppError> {
        let proxy = self.connection_proxy().await;
        let result = self
            .dingtalk
            .send_test(&proxy, &self.process_cancel())
            .await;
        if result.is_ok() {
            report_dingtalk(self, result).await;
        }
        result.map_err(Into::into)
    }
}

fn record_seen(seen: &mut VecDeque<(u64, String)>, account: u64, drop_id: &str) -> bool {
    let key = (account, drop_id.to_owned());
    if seen.contains(&key) {
        return false;
    }
    seen.push_back(key);
    if seen.len() > 1024 {
        seen.pop_front();
    }
    true
}

pub async fn run(app: Arc<Application>, events: broadcast::Receiver<Notification>) {
    tokio::join!(run_claims(app.clone(), events), control::run(app));
}

async fn run_claims(app: Arc<Application>, mut events: broadcast::Receiver<Notification>) {
    let mut telegram_seen = VecDeque::new();
    let mut webhook_seen = VecDeque::new();
    let mut dingtalk_seen = VecDeque::new();
    let shutdown = app.process_cancel();
    loop {
        let event = tokio::select! { biased;
            _ = shutdown.cancelled() => break,
            event = events.recv() => event,
        };
        let claim = match event {
            Ok(Notification {
                claim: Some(claim), ..
            }) => claim,
            Err(broadcast::error::RecvError::Closed) => break,
            _ => continue,
        };
        let owner = if let Some(accounts) = app.accounts() {
            let Ok(owner) = accounts.account_for_user(claim.account).await else {
                continue;
            };
            owner
        } else {
            app.clone()
        };
        if claim.cancel.is_cancelled()
            || owner.snapshot.read().await.login.user_id != Some(claim.account)
        {
            continue;
        }
        let tg_wanted = claim.epoch == app.telegram.epoch()
            && app.telegram.claim_enabled(claim.account)
            && record_seen(&mut telegram_seen, claim.account, &claim.drop_id);
        let wh_wanted = claim.webhook_epoch == app.webhook.epoch()
            && app.webhook.claim_enabled(claim.account)
            && record_seen(&mut webhook_seen, claim.account, &claim.drop_id);
        let dt_wanted = claim.dingtalk_epoch == app.dingtalk.epoch()
            && app.dingtalk.claim_enabled(claim.account)
            && record_seen(&mut dingtalk_seen, claim.account, &claim.drop_id);
        if !tg_wanted && !wh_wanted && !dt_wanted {
            continue;
        }
        let proxy = app.connection_proxy().await;
        let account_name = if let Some(accounts) = app.accounts() {
            let overview = accounts.overview().await;
            (overview.accounts.len() > 1)
                .then(|| {
                    overview
                        .accounts
                        .iter()
                        .find(|a| a.user_id == Some(claim.account))
                        .map(|a| a.name.clone())
                })
                .flatten()
        } else {
            None
        };
        let mut text = claim.message();
        if let Some(name) = &account_name {
            text = format!("{}\n{text}", html(name));
        }
        let tg_fut = async {
            if !tg_wanted {
                return None;
            }
            let res = tokio::select! { biased;
                _ = claim.cancel.cancelled() => Err(Error::Cancelled),
                result = app.telegram.send(
                    claim.epoch,
                    &text,
                    &proxy,
                    &shutdown,
                    MessageKind::Claim,
                    Some(&claim.image_url),
                ) => result,
            };
            Some(res)
        };
        let wh_fut = async {
            if !wh_wanted {
                return None;
            }
            Some(
                app.webhook
                    .send_claim(&claim, account_name.as_deref(), &proxy, &shutdown)
                    .await,
            )
        };
        let dt_fut = async {
            if !dt_wanted {
                return None;
            }
            Some(
                app.dingtalk
                    .send_claim(&claim, account_name.as_deref(), &proxy, &shutdown)
                    .await,
            )
        };
        let (tg_res, wh_res, dt_res) = tokio::join!(tg_fut, wh_fut, dt_fut);
        if let Some(result) = tg_res {
            report(&app, result).await;
        }
        if let Some(result) = wh_res {
            report_webhook(&app, result).await;
        }
        if let Some(result) = dt_res {
            report_dingtalk(&app, result).await;
        }
    }
}

async fn report(app: &Application, result: Result<(), Error>) {
    let event = ActivityEvent::new(
        "gui.backend.telegram_delivery_failed",
        Category::Connection,
        Severity::Warning,
        &[("operation", "telegram")],
    );
    match result {
        Ok(()) => {
            app.recover_activity(&event).await;
            app.telegram.failed.store(false, Ordering::SeqCst);
        }
        Err(Error::Cancelled | Error::Disabled) => {}
        Err(_) if !app.telegram.failed.swap(true, Ordering::SeqCst) => {
            app.record_activity(event).await;
        }
        Err(_) => {}
    }
}

async fn report_webhook(app: &Application, result: Result<(), WebhookError>) {
    let event = ActivityEvent::new(
        "gui.backend.webhook_delivery_failed",
        Category::Connection,
        Severity::Warning,
        &[("operation", "webhook")],
    );
    match result {
        Ok(()) => {
            app.recover_activity(&event).await;
            app.webhook.failed.store(false, Ordering::SeqCst);
        }
        Err(WebhookError::Cancelled | WebhookError::Disabled) => {}
        Err(_) if !app.webhook.failed.swap(true, Ordering::SeqCst) => {
            app.record_activity(event).await;
        }
        Err(_) => {}
    }
}

async fn report_dingtalk(app: &Application, result: Result<(), DingtalkError>) {
    let event = ActivityEvent::new(
        "gui.backend.dingtalk_delivery_failed",
        Category::Connection,
        Severity::Warning,
        &[("operation", "dingtalk")],
    );
    match result {
        Ok(()) => {
            app.recover_activity(&event).await;
            app.dingtalk.failed.store(false, Ordering::SeqCst);
        }
        Err(DingtalkError::Cancelled | DingtalkError::Disabled) => {}
        Err(_) if !app.dingtalk.failed.swap(true, Ordering::SeqCst) => {
            app.record_activity(event).await;
        }
        Err(_) => {}
    }
}

#[cfg(test)]
mod tests;
