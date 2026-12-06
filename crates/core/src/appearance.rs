#![forbid(unsafe_code)]

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

use base64::{
    Engine,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::store::{atomic_json, read_json};

pub const MAX_BACKGROUND_BYTES: usize = 10 * 1024 * 1024;
const BACKGROUND_PREFIX: &str = "background.";
const DEFAULT_OPACITY: u8 = 25;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
    System,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundFit {
    #[default]
    Cover,
    Contain,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AppearanceUpdate {
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default)]
    pub background_url: String,
    #[serde(default = "default_opacity")]
    pub background_opacity: u8,
    #[serde(default)]
    pub background_blur: u8,
    #[serde(default)]
    pub background_fit: BackgroundFit,
}

impl Default for AppearanceUpdate {
    fn default() -> Self {
        Self {
            theme: ThemeMode::default(),
            background_url: String::new(),
            background_opacity: default_opacity(),
            background_blur: 0,
            background_fit: BackgroundFit::default(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AppearanceView {
    pub theme: ThemeMode,
    pub background_url: String,
    pub background_opacity: u8,
    pub background_blur: u8,
    pub background_fit: BackgroundFit,
    pub has_uploaded_background: bool,
    pub background_version: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackgroundImage {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AppearanceError {
    #[error("invalid_appearance")]
    Invalid,
    #[error("invalid_background")]
    InvalidBackground,
    #[error("appearance_storage")]
    Storage,
}

impl AppearanceError {
    pub fn code(self) -> &'static str {
        match self {
            Self::Invalid => "invalid_appearance",
            Self::InvalidBackground => "invalid_background",
            Self::Storage => "appearance_storage",
        }
    }
}

fn default_opacity() -> u8 {
    DEFAULT_OPACITY
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Config {
    #[serde(default)]
    theme: ThemeMode,
    #[serde(default)]
    background_url: String,
    #[serde(default = "default_opacity")]
    background_opacity: u8,
    #[serde(default)]
    background_blur: u8,
    #[serde(default)]
    background_fit: BackgroundFit,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: ThemeMode::default(),
            background_url: String::new(),
            background_opacity: default_opacity(),
            background_blur: 0,
            background_fit: BackgroundFit::default(),
        }
    }
}

impl Config {
    fn valid(&self) -> bool {
        self.background_opacity <= 100
            && self.background_blur <= 24
            && valid_background_url(&self.background_url)
    }
}

fn valid_background_url(value: &str) -> bool {
    value.is_empty()
        || (value.len() <= 2048
            && !value.chars().any(char::is_control)
            && url::Url::parse(value).is_ok_and(|url| {
                url.scheme() == "https"
                    && url.host_str().is_some_and(|host| !host.is_empty())
                    && url.username().is_empty()
                    && url.password().is_none()
            }))
}

#[derive(Clone, Debug)]
struct BackgroundMeta {
    path: PathBuf,
    content_type: &'static str,
    version: String,
}

struct State {
    config: Config,
    background: Option<BackgroundMeta>,
    unreadable: bool,
}

pub struct AppearanceStore {
    directory: PathBuf,
    path: PathBuf,
    state: Mutex<State>,
}

impl AppearanceStore {
    pub fn open(directory: &Path) -> anyhow::Result<Self> {
        let path = directory.join("appearance.json");
        let (config, unreadable) = match read_json::<Config>(&path) {
            Ok(Some(config)) if config.valid() => (config, false),
            Ok(None) => (Config::default(), false),
            _ => {
                tracing::error!("Cannot read appearance settings; preserving the original file");
                (Config::default(), true)
            }
        };
        let background = find_background(directory);
        Ok(Self {
            directory: directory.to_owned(),
            path,
            state: Mutex::new(State {
                config,
                background,
                unreadable,
            }),
        })
    }

    pub fn view(&self) -> AppearanceView {
        let state = self.state.lock().unwrap();
        view_from(&state)
    }

    pub fn update(&self, update: AppearanceUpdate) -> Result<AppearanceView, AppearanceError> {
        let config = Config {
            theme: update.theme,
            background_url: update.background_url.trim().to_owned(),
            background_opacity: update.background_opacity,
            background_blur: update.background_blur,
            background_fit: update.background_fit,
        };
        if !config.valid() {
            return Err(AppearanceError::Invalid);
        }
        let mut state = self.state.lock().unwrap();
        if state.unreadable {
            return Err(AppearanceError::Storage);
        }
        atomic_json(&self.path, &config).map_err(|_| AppearanceError::Storage)?;
        state.config = config;
        Ok(view_from(&state))
    }

    pub fn upload_background(&self, bytes: &[u8]) -> Result<AppearanceView, AppearanceError> {
        if bytes.is_empty() || bytes.len() > MAX_BACKGROUND_BYTES {
            return Err(AppearanceError::InvalidBackground);
        }
        let (extension, content_type) =
            detect_background(bytes).ok_or(AppearanceError::InvalidBackground)?;
        let mut state = self.state.lock().unwrap();
        if state.unreadable {
            return Err(AppearanceError::Storage);
        }
        let target = self
            .directory
            .join(format!("{BACKGROUND_PREFIX}{extension}"));
        let mut temporary = tempfile::NamedTempFile::new_in(&self.directory)
            .map_err(|_| AppearanceError::Storage)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            temporary
                .as_file()
                .set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(|_| AppearanceError::Storage)?;
        }
        temporary
            .write_all(bytes)
            .map_err(|_| AppearanceError::Storage)?;
        temporary
            .as_file()
            .sync_all()
            .map_err(|_| AppearanceError::Storage)?;
        temporary
            .persist(&target)
            .map_err(|_| AppearanceError::Storage)?;
        if cleanup_background(&self.directory, Some(&target)).is_err() {
            // The new background is already durable; leaving a stale image is
            // less harmful than reporting a failed upload after replacing it.
            tracing::warn!("Cannot remove an old appearance background");
        }
        state.background = Some(BackgroundMeta {
            path: target,
            content_type,
            version: background_version(bytes),
        });
        Ok(view_from(&state))
    }

    pub fn upload_background_base64(&self, data: &str) -> Result<AppearanceView, AppearanceError> {
        let encoded = data.trim();
        let max_encoded = (MAX_BACKGROUND_BYTES.saturating_mul(4) / 3).saturating_add(4);
        if encoded.is_empty() || encoded.len() > max_encoded {
            return Err(AppearanceError::InvalidBackground);
        }
        let bytes = STANDARD
            .decode(encoded)
            .or_else(|_| STANDARD_NO_PAD.decode(encoded))
            .or_else(|_| URL_SAFE.decode(encoded))
            .or_else(|_| URL_SAFE_NO_PAD.decode(encoded))
            .map_err(|_| AppearanceError::InvalidBackground)?;
        self.upload_background(&bytes)
    }

    pub fn read_background(&self) -> Result<Option<BackgroundImage>, AppearanceError> {
        let background = {
            let state = self.state.lock().unwrap();
            state
                .background
                .as_ref()
                .map(|background| (background.path.clone(), background.content_type))
        };
        let Some((path, content_type)) = background else {
            return Ok(None);
        };
        match fs::read(path) {
            Ok(bytes) if bytes.len() <= MAX_BACKGROUND_BYTES => Ok(Some(BackgroundImage {
                bytes,
                content_type,
            })),
            Ok(_) => Err(AppearanceError::Storage),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(AppearanceError::Storage),
        }
    }

    pub fn read_background_base64(&self) -> Result<Option<String>, AppearanceError> {
        Ok(self
            .read_background()?
            .map(|background| STANDARD.encode(background.bytes)))
    }

    pub fn background_content_type(&self) -> Option<&'static str> {
        self.state
            .lock()
            .unwrap()
            .background
            .as_ref()
            .map(|background| background.content_type)
    }

    pub fn delete_background(&self) -> Result<AppearanceView, AppearanceError> {
        let mut state = self.state.lock().unwrap();
        if state.unreadable {
            return Err(AppearanceError::Storage);
        }
        cleanup_background(&self.directory, None).map_err(|_| AppearanceError::Storage)?;
        state.background = None;
        Ok(view_from(&state))
    }
}

fn view_from(state: &State) -> AppearanceView {
    AppearanceView {
        theme: state.config.theme,
        background_url: state.config.background_url.clone(),
        background_opacity: state.config.background_opacity,
        background_blur: state.config.background_blur,
        background_fit: state.config.background_fit,
        has_uploaded_background: state.background.is_some(),
        background_version: state
            .background
            .as_ref()
            .map_or_else(String::new, |background| background.version.clone()),
    }
}

fn background_version(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))[..16].to_owned()
}

fn detect_background(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("png", "image/png"))
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some(("jpg", "image/jpeg"))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(("gif", "image/gif"))
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(("webp", "image/webp"))
    } else if is_avif(bytes) {
        Some(("avif", "image/avif"))
    } else {
        None
    }
}

fn is_avif(bytes: &[u8]) -> bool {
    if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
        return false;
    }
    let major = &bytes[8..12];
    if major == b"avif" || major == b"avis" {
        return true;
    }
    bytes.get(16..).is_some_and(|brands| {
        brands
            .as_chunks::<4>()
            .0
            .iter()
            .any(|brand| brand == b"avif" || brand == b"avis")
    })
}

fn content_type_for_extension(extension: &str) -> Option<&'static str> {
    match extension {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "avif" => Some("image/avif"),
        _ => None,
    }
}

fn find_background(directory: &Path) -> Option<BackgroundMeta> {
    let mut paths: Vec<_> = fs::read_dir(directory)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(BACKGROUND_PREFIX))
        })
        .collect();
    paths.sort();
    for path in paths {
        let Some(extension) = path.extension().and_then(|extension| extension.to_str()) else {
            continue;
        };
        let Some(content_type) = content_type_for_extension(extension) else {
            continue;
        };
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if bytes.is_empty() || bytes.len() > MAX_BACKGROUND_BYTES {
            continue;
        }
        if detect_background(&bytes).is_none_or(|(detected, _)| detected != extension) {
            continue;
        }
        return Some(BackgroundMeta {
            path,
            content_type,
            version: background_version(&bytes),
        });
    }
    None
}

fn cleanup_background(directory: &Path, keep: Option<&Path>) -> std::io::Result<()> {
    let mut first_error = None;
    for entry in fs::read_dir(directory)? {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                first_error.get_or_insert(error);
                continue;
            }
        };
        let name = entry.file_name();
        if !name
            .to_str()
            .is_some_and(|name| name.starts_with(BACKGROUND_PREFIX))
        {
            continue;
        }
        let path = entry.path();
        if keep.is_some_and(|keep| keep == path)
            || !entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            continue;
        }
        if let Err(error) = fs::remove_file(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png() -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend_from_slice(b"dashboard background");
        bytes
    }

    fn jpeg() -> Vec<u8> {
        let mut bytes = b"\xff\xd8\xff".to_vec();
        bytes.extend_from_slice(b"dashboard background");
        bytes
    }

    fn background_files(directory: &Path) -> Vec<String> {
        let mut files: Vec<_> = fs::read_dir(directory)
            .unwrap()
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name().to_str()?.to_owned();
                name.starts_with(BACKGROUND_PREFIX).then_some(name)
            })
            .collect();
        files.sort();
        files
    }

    #[test]
    fn defaults_validation_and_round_trip_survive_restart() {
        let directory = tempfile::tempdir().unwrap();
        let store = AppearanceStore::open(directory.path()).unwrap();
        let view = store.view();
        assert_eq!(view.theme, ThemeMode::Dark);
        assert_eq!(view.background_fit, BackgroundFit::Cover);
        assert_eq!(view.background_opacity, 25);
        assert_eq!(view.background_blur, 0);
        assert_eq!(view.background_url, "");
        assert!(!view.has_uploaded_background);
        assert_eq!(view.background_version, "");

        for invalid in [
            AppearanceUpdate {
                background_url: "http://example.com/background.png".into(),
                ..Default::default()
            },
            AppearanceUpdate {
                background_url: "https://user@example.com/background.png".into(),
                ..Default::default()
            },
            AppearanceUpdate {
                background_opacity: 101,
                ..Default::default()
            },
            AppearanceUpdate {
                background_blur: 25,
                ..Default::default()
            },
        ] {
            assert_eq!(store.update(invalid), Err(AppearanceError::Invalid));
        }

        let saved = store
            .update(AppearanceUpdate {
                theme: ThemeMode::System,
                background_url: "https://example.com/background.webp".into(),
                background_opacity: 70,
                background_blur: 24,
                background_fit: BackgroundFit::Contain,
            })
            .unwrap();
        assert_eq!(saved.theme, ThemeMode::System);
        drop(store);

        let reopened = AppearanceStore::open(directory.path()).unwrap();
        assert_eq!(reopened.view(), saved);
        assert_eq!(
            serde_json::from_slice::<AppearanceUpdate>(
                br#"{"theme":"light","background_opacity":40}"#
            )
            .unwrap()
            .background_blur,
            0
        );
    }

    #[test]
    fn images_are_sniffed_hashed_replaced_and_deleted() {
        let directory = tempfile::tempdir().unwrap();
        let store = AppearanceStore::open(directory.path()).unwrap();
        let png = png();
        let uploaded = store
            .upload_background_base64(&STANDARD.encode(&png))
            .unwrap();
        assert!(uploaded.has_uploaded_background);
        assert_eq!(uploaded.background_version.len(), 16);
        assert_eq!(
            uploaded.background_version,
            hex::encode(Sha256::digest(&png))[..16]
        );
        assert_eq!(background_files(directory.path()), ["background.png"]);
        assert_eq!(
            store.read_background().unwrap(),
            Some(BackgroundImage {
                bytes: png.clone(),
                content_type: "image/png",
            })
        );
        assert_eq!(
            store.read_background_base64().unwrap(),
            Some(STANDARD.encode(&png))
        );
        assert_eq!(store.background_content_type(), Some("image/png"));

        let jpeg = jpeg();
        let replaced = store.upload_background(&jpeg).unwrap();
        assert_eq!(background_files(directory.path()), ["background.jpg"]);
        assert_eq!(
            replaced.background_version,
            hex::encode(Sha256::digest(&jpeg))[..16]
        );
        assert_eq!(store.background_content_type(), Some("image/jpeg"));

        drop(store);
        let reopened = AppearanceStore::open(directory.path()).unwrap();
        assert!(reopened.view().has_uploaded_background);
        assert_eq!(reopened.read_background().unwrap().unwrap().bytes, jpeg);
        let deleted = reopened.delete_background().unwrap();
        assert!(!deleted.has_uploaded_background);
        assert_eq!(deleted.background_version, "");
        assert!(background_files(directory.path()).is_empty());
        assert_eq!(reopened.read_background().unwrap(), None);
    }

    #[test]
    fn uploads_reject_unknown_svg_oversized_and_invalid_base64() {
        let directory = tempfile::tempdir().unwrap();
        let store = AppearanceStore::open(directory.path()).unwrap();
        for bytes in [
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>".as_slice(),
            b"not an image".as_slice(),
            b"".as_slice(),
        ] {
            assert_eq!(
                store.upload_background(bytes),
                Err(AppearanceError::InvalidBackground)
            );
        }
        assert_eq!(
            store.upload_background_base64("not base64!"),
            Err(AppearanceError::InvalidBackground)
        );
        let oversized = vec![0; MAX_BACKGROUND_BYTES + 1];
        assert_eq!(
            store.upload_background(&oversized),
            Err(AppearanceError::InvalidBackground)
        );
        assert!(background_files(directory.path()).is_empty());
        assert!(!store.view().has_uploaded_background);
    }

    #[test]
    fn webp_and_avif_magic_are_accepted() {
        let directory = tempfile::tempdir().unwrap();
        let store = AppearanceStore::open(directory.path()).unwrap();
        let mut webp = b"RIFF\0\0\0\0WEBP".to_vec();
        webp.extend_from_slice(b"payload");
        assert_eq!(
            store
                .upload_background(&webp)
                .unwrap()
                .background_version
                .len(),
            16
        );
        assert_eq!(store.background_content_type(), Some("image/webp"));

        let mut avif = b"\0\0\0\x1cftypavif".to_vec();
        avif.extend_from_slice(b"\0\0\0\0avif");
        store.upload_background(&avif).unwrap();
        assert_eq!(store.background_content_type(), Some("image/avif"));
        assert_eq!(background_files(directory.path()), ["background.avif"]);
    }

    #[test]
    fn unreadable_settings_are_preserved_and_block_mutations() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("appearance.json"), b"{broken").unwrap();
        let store = AppearanceStore::open(directory.path()).unwrap();
        assert_eq!(store.view().theme, ThemeMode::Dark);
        assert_eq!(
            store.update(AppearanceUpdate::default()),
            Err(AppearanceError::Storage)
        );
        assert_eq!(
            store.upload_background(&png()),
            Err(AppearanceError::Storage)
        );
        assert_eq!(store.delete_background(), Err(AppearanceError::Storage));
        assert_eq!(
            fs::read(directory.path().join("appearance.json")).unwrap(),
            b"{broken"
        );
    }
}
