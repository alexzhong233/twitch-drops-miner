use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use chrono::{DateTime, Local, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use unicode_casefold::UnicodeCaseFold;

pub fn fold(value: &str) -> String {
    value.case_fold().collect()
}

pub fn normalize_names(values: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    values
        .iter()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty() && seen.insert(fold(value)))
        .map(str::to_owned)
        .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct GameMetadata {
    pub id: String,
    pub name: String,
    pub box_art_url: String,
}

impl GameMetadata {
    pub(crate) fn valid(&self) -> bool {
        !self.id.is_empty()
            && self.id.len() <= 20
            && self.id.bytes().all(|b| b.is_ascii_digit())
            && self.id.parse::<u64>().is_ok_and(|id| id > 0)
            && !self.name.trim().is_empty()
            && self.name.len() <= 1024
            && !self.name.chars().any(char::is_control)
            && self.box_art_url.len() <= 2048
            && (self.box_art_url.is_empty()
                || url::Url::parse(&self.box_art_url).is_ok_and(|url| {
                    url.scheme() == "https"
                        && url.host_str() == Some("static-cdn.jtvnw.net")
                        && url.username().is_empty()
                        && url.password().is_none()
                        && url.port().is_none()
                        && url.path().starts_with("/ttv-boxart/")
                }))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Filters {
    pub game_name_search: Vec<String>,
    pub hide_selected_games: bool,
    pub show_benefit_badge: bool,
    pub show_benefit_emote: bool,
    pub show_benefit_item: bool,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            game_name_search: vec![],
            hide_selected_games: false,
            show_benefit_badge: true,
            show_benefit_emote: true,
            show_benefit_item: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MiningPriorityMode {
    #[default]
    Manual,
    ShortEvents,
    EndingSoonest,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProgressTimeFormat {
    #[default]
    Minutes,
    HoursMinutes,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct MiningHours {
    pub enabled: bool,
    pub start: String,
    pub end: String,
}

impl Default for MiningHours {
    fn default() -> Self {
        Self {
            enabled: false,
            start: "08:00".into(),
            end: "22:00".into(),
        }
    }
}

impl MiningHours {
    pub fn valid(&self) -> bool {
        let valid_clock = |value: &str| {
            value.len() == 5
                && value.as_bytes().get(2) == Some(&b':')
                && value
                    .bytes()
                    .enumerate()
                    .all(|(i, b)| i == 2 || b.is_ascii_digit())
                && NaiveTime::parse_from_str(value, "%H:%M").is_ok()
        };
        valid_clock(&self.start) && valid_clock(&self.end)
    }

    pub fn allows_at(&self, time: NaiveTime) -> bool {
        if !self.enabled {
            return true;
        }
        let Ok(start) = NaiveTime::parse_from_str(&self.start, "%H:%M") else {
            return true;
        };
        let Ok(end) = NaiveTime::parse_from_str(&self.end, "%H:%M") else {
            return true;
        };
        if start == end {
            true
        } else if start < end {
            time >= start && time < end
        } else {
            time >= start || time < end
        }
    }

    pub fn allows_now(&self) -> bool {
        self.allows_at(Local::now().time())
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SettingsIndex {
    compiled: Option<Arc<CompiledSettingsIndex>>,
}

#[derive(Debug)]
struct CompiledSettingsIndex {
    games_source: Vec<String>,
    games: HashMap<String, usize>,
    priority_source: Vec<String>,
    priority: HashSet<String>,
    blacklist_source: Vec<String>,
    blacklist_folded: Vec<(String, String)>,
}

impl PartialEq for SettingsIndex {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub games_to_watch: Vec<String>,
    #[serde(default)]
    pub priority_games: Vec<String>,
    pub game_metadata: Vec<GameMetadata>,
    pub mining_paused: bool,
    pub mining_paused_until: Option<DateTime<Utc>>,
    pub mining_hours: MiningHours,
    pub prefer_followed_channels: bool,
    pub skip_banned_channels: bool,
    pub enable_open_reward_campaigns: bool,
    pub auto_claim_drops: bool,
    pub skip_insufficient_time: bool,
    pub show_progress_percentage: bool,
    pub show_progress_time: bool,
    pub show_progress_countdown: bool,
    pub progress_time_format: ProgressTimeFormat,
    pub mining_priority_mode: MiningPriorityMode,
    pub priority_probe_interval_seconds: u32,
    pub preempt_buffer_minutes: u32,
    pub auto_mine_badges: bool,
    pub auto_mine_emotes: bool,
    pub drop_name_blacklist: Vec<String>,
    pub inventory_filters: Filters,
    pub inventory_list_view: bool,
    pub mining_benefits: BTreeMap<String, bool>,
    pub proxy: String,
    pub connection_quality: u8,
    pub minimum_refresh_interval_minutes: u32,
    #[serde(skip)]
    pub(crate) index: SettingsIndex,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            games_to_watch: vec![],
            priority_games: vec![],
            game_metadata: vec![],
            mining_paused: false,
            mining_paused_until: None,
            mining_hours: MiningHours::default(),
            prefer_followed_channels: false,
            skip_banned_channels: false,
            enable_open_reward_campaigns: false,
            auto_claim_drops: true,
            skip_insufficient_time: false,
            show_progress_percentage: false,
            show_progress_time: true,
            show_progress_countdown: false,
            progress_time_format: ProgressTimeFormat::Minutes,
            mining_priority_mode: MiningPriorityMode::Manual,
            priority_probe_interval_seconds: 120,
            preempt_buffer_minutes: 15,
            auto_mine_badges: false,
            auto_mine_emotes: false,
            drop_name_blacklist: vec![],
            inventory_filters: Filters::default(),
            inventory_list_view: false,
            mining_benefits: ["BADGE", "DIRECT_ENTITLEMENT", "EMOTE", "UNKNOWN"]
                .into_iter()
                .map(|kind| (kind.to_owned(), true))
                .collect(),
            proxy: String::new(),
            connection_quality: 3,
            minimum_refresh_interval_minutes: 30,
            index: SettingsIndex::default(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("invalid_settings")]
pub struct InvalidSettings;

impl Settings {
    pub fn from_saved(value: Value) -> Result<Self, InvalidSettings> {
        let mut result: Self = serde_json::from_value(value).map_err(|_| InvalidSettings)?;
        result.connection_quality = result.connection_quality.clamp(1, 6);
        result.normalize()?;
        Ok(result)
    }

    fn normalize(&mut self) -> Result<(), InvalidSettings> {
        self.games_to_watch = normalize_names(&self.games_to_watch);
        self.priority_games = normalize_names(&self.priority_games);
        self.drop_name_blacklist = normalize_names(&self.drop_name_blacklist);
        self.inventory_filters.game_name_search =
            normalize_names(&self.inventory_filters.game_name_search);
        self.proxy = self.proxy.trim().to_owned();
        self.mining_hours.start = self.mining_hours.start.trim().to_owned();
        self.mining_hours.end = self.mining_hours.end.trim().to_owned();
        if !(1..=6).contains(&self.connection_quality)
            || !(1..=1440).contains(&self.minimum_refresh_interval_minutes)
            || !(self.priority_probe_interval_seconds == 0
                || (60..=3600).contains(&self.priority_probe_interval_seconds))
            || self.preempt_buffer_minutes > 240
            || !self.mining_hours.valid()
            || self.games_to_watch.len() > 1000
            || self.priority_games.len() > 1000
            || self.drop_name_blacklist.len() > 1000
            || self
                .games_to_watch
                .iter()
                .chain(&self.priority_games)
                .chain(&self.drop_name_blacklist)
                .any(|name| name.len() > 1024)
            || self.proxy.len() > 4096
            || self.game_metadata.len() > 1000
            || self.game_metadata.iter().any(|game| !game.valid())
        {
            return Err(InvalidSettings);
        }
        let selected: HashSet<_> = self.games_to_watch.iter().map(|name| fold(name)).collect();
        self.priority_games
            .retain(|name| selected.contains(&fold(name)));
        let mut seen = HashSet::new();
        self.game_metadata.retain(|game| {
            let key = fold(&game.name);
            selected.contains(&key) && seen.insert(key)
        });
        validate_proxy(&self.proxy)?;
        self.mining_benefits.retain(|key, _| {
            matches!(
                key.as_str(),
                "BADGE" | "DIRECT_ENTITLEMENT" | "EMOTE" | "UNKNOWN"
            )
        });
        for (kind, enabled) in Self::default().mining_benefits {
            self.mining_benefits.entry(kind).or_insert(enabled);
        }
        self.rebuild_index();
        Ok(())
    }

    fn rebuild_index(&mut self) {
        let mut games = HashMap::with_capacity(self.games_to_watch.len());
        for (priority, game) in self.games_to_watch.iter().enumerate() {
            games.entry(fold(game)).or_insert(priority);
        }
        let priority_source = self.priority_games.clone();
        let priority = self.priority_games.iter().map(|name| fold(name)).collect();
        let blacklist_folded = self
            .drop_name_blacklist
            .iter()
            .filter(|word| !word.is_empty())
            .map(|word| (word.clone(), fold(word)))
            .collect();
        self.index = SettingsIndex {
            compiled: Some(Arc::new(CompiledSettingsIndex {
                games_source: self.games_to_watch.clone(),
                games,
                priority_source,
                priority,
                blacklist_source: self.drop_name_blacklist.clone(),
                blacklist_folded,
            })),
        };
    }

    pub(crate) fn folded_blacklist(&self) -> Option<&[(String, String)]> {
        let compiled = self.index.compiled.as_ref()?;
        (compiled.blacklist_source == self.drop_name_blacklist)
            .then_some(compiled.blacklist_folded.as_slice())
    }

    pub fn patched(&self, patch: &Value) -> Result<Self, InvalidSettings> {
        let updates = patch.as_object().ok_or(InvalidSettings)?;
        let mut current = serde_json::to_value(self).map_err(|_| InvalidSettings)?;
        for (key, value) in updates {
            if (value.is_null() && key != "mining_paused_until") || current.get(key).is_none() {
                continue;
            }
            if matches!(
                key.as_str(),
                "inventory_filters" | "mining_benefits" | "mining_hours"
            ) {
                let fields = value.as_object().ok_or(InvalidSettings)?;
                let target = current[key].as_object_mut().ok_or(InvalidSettings)?;
                for (name, value) in fields {
                    if target.contains_key(name) {
                        target.insert(name.clone(), value.clone());
                    }
                }
            } else {
                current[key] = value.clone();
            }
        }
        let mut result: Self = serde_json::from_value(current).map_err(|_| InvalidSettings)?;
        result.normalize()?;
        Ok(result)
    }

    pub fn timed_pause_active(&self, now: DateTime<Utc>) -> bool {
        self.mining_paused_until.is_some_and(|until| now < until)
    }

    pub fn outside_mining_hours(&self) -> bool {
        !self.mining_hours.allows_now()
    }

    pub fn effective_paused(&self, now: DateTime<Utc>) -> bool {
        self.mining_paused || self.timed_pause_active(now) || self.outside_mining_hours()
    }

    pub fn pause_reason(&self, now: DateTime<Utc>) -> Option<crate::dto::PauseReason> {
        if self.mining_paused {
            Some(crate::dto::PauseReason::Manual)
        } else if self.timed_pause_active(now) {
            Some(crate::dto::PauseReason::Timed)
        } else if self.outside_mining_hours() {
            Some(crate::dto::PauseReason::Schedule)
        } else {
            None
        }
    }

    pub fn selected(&self, name: &str) -> bool {
        if self.games_to_watch.is_empty() {
            return false;
        }
        let name = fold(name);
        if let Some(compiled) = &self.index.compiled
            && compiled.games_source == self.games_to_watch
        {
            return compiled.games.contains_key(&name);
        }
        self.games_to_watch.iter().any(|game| fold(game) == name)
    }

    pub fn is_priority_game(&self, name: &str) -> bool {
        if self.priority_games.is_empty() {
            return false;
        }
        let name = fold(name);
        if let Some(compiled) = &self.index.compiled
            && compiled.priority_source == self.priority_games
            && compiled.games_source == self.games_to_watch
        {
            return compiled.priority.contains(&name) && compiled.games.contains_key(&name);
        }
        self.games_to_watch.iter().any(|game| fold(game) == name)
            && self.priority_games.iter().any(|game| fold(game) == name)
    }

    pub fn game_priority(&self, name: Option<&str>) -> usize {
        if self.games_to_watch.is_empty() {
            return usize::MAX;
        }
        name.and_then(|name| {
            let name = fold(name);
            if let Some(compiled) = &self.index.compiled
                && compiled.games_source == self.games_to_watch
            {
                return compiled.games.get(&name).copied();
            }
            self.games_to_watch
                .iter()
                .position(|game| fold(game) == name)
        })
        .unwrap_or(usize::MAX)
    }
}

pub fn validate_proxy(proxy: &str) -> Result<(), InvalidSettings> {
    if proxy.is_empty() {
        return Ok(());
    }
    let url = url::Url::parse(proxy).map_err(|_| InvalidSettings)?;
    if !matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h")
        || url.host_str().is_none()
        || url.port_or_known_default().is_none() && !url.scheme().starts_with("socks")
        || url.query().is_some()
        || url.fragment().is_some()
        || !matches!(url.path(), "" | "/")
    {
        return Err(InvalidSettings);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_metadata_is_optional_bounded_and_kept_only_for_selected_names() {
        let metadata = json!({"id":"33214", "name":"Fortnite", "box_art_url":"https://static-cdn.jtvnw.net/ttv-boxart/33214-{width}x{height}.jpg"});
        let original = Settings::from_saved(json!({"games_to_watch":["Rust"]})).unwrap();
        assert!(original.game_metadata.is_empty());
        let saved = original.patched(&json!({"games_to_watch":["fortnite"], "game_metadata":[metadata.clone(), metadata.clone()]})).unwrap();
        let restored = Settings::from_saved(serde_json::to_value(&saved).unwrap()).unwrap();
        assert_eq!(restored.game_metadata.len(), 1);
        assert_eq!(restored.game_metadata[0].name, "Fortnite");
        let unicode = original.patched(&json!({"games_to_watch":["STRASSE"], "game_metadata":[{"id":"1", "name":"Straße", "box_art_url":""}]})).unwrap();
        let mut view = crate::dto::SettingsView {
            values: unicode,
            ..Default::default()
        };
        view.refresh_game_keys();
        assert_eq!(view.game_keys["Straße"], view.game_keys["STRASSE"]);
        assert!(original.patched(&json!({"games_to_watch": (0..1001).map(|n| format!("Game {n}")).collect::<Vec<_>>(), "game_metadata":[metadata.clone()]})).is_err());
        assert!(
            restored
                .patched(&json!({"games_to_watch":[]}))
                .unwrap()
                .game_metadata
                .is_empty()
        );
        for (field, value) in [
            ("id", "0"),
            ("id", "invalid"),
            ("name", "bad\nname"),
            ("box_art_url", "https://other.example/ttv-boxart/game.jpg"),
            (
                "box_art_url",
                "https://user:secret@static-cdn.jtvnw.net/ttv-boxart/game.jpg",
            ),
        ] {
            let mut invalid = metadata.clone();
            invalid[field] = value.into();
            assert!(
                original
                    .patched(&json!({"game_metadata":[invalid]}))
                    .is_err()
            );
        }
    }
    use serde_json::json;

    #[test]
    fn auto_claim_defaults_on_and_preserves_a_saved_opt_out() {
        let original = Settings::from_saved(json!({"games_to_watch":["Rust"]})).unwrap();
        assert!(original.auto_claim_drops);
        let disabled = original
            .patched(&json!({"auto_claim_drops":false}))
            .unwrap();
        let updated = disabled.patched(&json!({"mining_paused":true})).unwrap();
        let restored = Settings::from_saved(serde_json::to_value(updated).unwrap()).unwrap();
        assert!(!restored.auto_claim_drops);
        assert!(restored.mining_paused);
        assert_eq!(restored.games_to_watch, original.games_to_watch);
        assert!(
            restored
                .patched(&json!({"auto_claim_drops":true}))
                .unwrap()
                .auto_claim_drops
        );
        for invalid in [json!("false"), json!(0), json!([])] {
            assert!(
                original
                    .patched(&json!({"auto_claim_drops":invalid}))
                    .is_err()
            );
            assert!(Settings::from_saved(json!({"auto_claim_drops":invalid})).is_err());
        }
    }

    #[test]
    fn pause_defaults_off_and_survives_settings_updates_and_reload() {
        let original = Settings::from_saved(json!({"games_to_watch":["Rust"]})).unwrap();
        assert!(!original.mining_paused);
        let paused = original.patched(&json!({"mining_paused":true})).unwrap();
        let updated = paused.patched(&json!({"connection_quality":4})).unwrap();
        let restored = Settings::from_saved(serde_json::to_value(updated).unwrap()).unwrap();
        assert!(restored.mining_paused);
        assert_eq!(restored.games_to_watch, original.games_to_watch);
        assert!(
            !restored
                .patched(&json!({"mining_paused":false}))
                .unwrap()
                .mining_paused
        );
        assert!(original.patched(&json!({"mining_paused":"true"})).is_err());
    }

    #[test]
    fn connection_quality_defaults_to_three_and_preserves_saved_values() {
        assert_eq!(Settings::default().connection_quality, 3);
        assert_eq!(
            Settings::from_saved(json!({})).unwrap().connection_quality,
            3
        );
        for quality in 1..=6 {
            let settings = Settings::from_saved(json!({"connection_quality": quality})).unwrap();
            assert_eq!(settings.connection_quality, quality);
        }
    }

    #[test]
    fn mining_priority_defaults_round_trips_and_rejects_unknown_modes() {
        let original = Settings::from_saved(json!({"games_to_watch":["Rust", "Other"]})).unwrap();
        assert_eq!(
            serde_json::to_value(&original).unwrap()["mining_priority_mode"],
            "manual"
        );
        for mode in ["manual", "short_events", "ending_soonest"] {
            let updated = original
                .patched(&json!({"mining_priority_mode":mode}))
                .unwrap();
            let encoded = serde_json::to_value(&updated).unwrap();
            assert_eq!(encoded["mining_priority_mode"], mode);
            assert_eq!(updated.games_to_watch, original.games_to_watch);
            assert!(Settings::from_saved(encoded).unwrap() == updated);
            assert!(
                updated
                    .patched(&json!({"auto_mine_badges":true}))
                    .unwrap()
                    .games_to_watch
                    == original.games_to_watch
            );
        }
        for invalid in [json!("fastest"), json!(true), json!(1)] {
            assert!(
                original
                    .patched(&json!({"mining_priority_mode":invalid}))
                    .is_err()
            );
            assert!(Settings::from_saved(json!({"mining_priority_mode":invalid})).is_err());
        }
    }

    #[test]
    fn priority_games_normalize_prune_and_match_folded_names() {
        let settings = Settings::from_saved(json!({
            "games_to_watch": ["Rust", "Apex Legends", "Straße"],
            "priority_games": [" rust ", "RUST", "Unknown", "STRASSE", ""]
        }))
        .unwrap();
        assert_eq!(settings.priority_games, ["rust", "STRASSE"]);
        assert!(settings.is_priority_game("RUST"));
        assert!(settings.is_priority_game("Straße"));
        assert!(!settings.is_priority_game("Apex Legends"));
        assert!(!settings.is_priority_game("Unknown"));
        assert_eq!(settings.game_priority(Some("Rust")), 0);

        let restored = Settings::from_saved(serde_json::to_value(&settings).unwrap()).unwrap();
        assert_eq!(restored.priority_games, settings.priority_games);
        assert!(restored.is_priority_game("rust"));

        let pruned = settings
            .patched(&json!({"games_to_watch": ["Apex Legends"]}))
            .unwrap();
        assert!(pruned.priority_games.is_empty());
        assert!(!pruned.is_priority_game("Straße"));

        let selected = pruned
            .patched(&json!({
                "games_to_watch": ["Rust", "Apex Legends"],
                "priority_games": [" APEX LEGENDS ", "unknown", "apex legends"]
            }))
            .unwrap();
        assert_eq!(selected.priority_games, ["APEX LEGENDS"]);
        assert!(selected.is_priority_game("apex legends"));
        assert!(!selected.is_priority_game("unknown"));

        // In-place mutation must not read a stale cached priority set.
        let mut mutated = selected;
        mutated.games_to_watch = vec!["Rust".into()];
        assert!(!mutated.is_priority_game("Apex Legends"));
        mutated.games_to_watch = vec!["Apex Legends".into()];
        assert!(mutated.is_priority_game("apex legends"));
    }

    #[test]
    fn priority_probe_and_preempt_buffer_defaults_and_validate_bounds() {
        let defaults = Settings::default();
        assert_eq!(defaults.priority_probe_interval_seconds, 120);
        assert_eq!(defaults.preempt_buffer_minutes, 15);
        let old = Settings::from_saved(json!({"games_to_watch": ["Rust"]})).unwrap();
        assert_eq!(old.priority_probe_interval_seconds, 120);
        assert_eq!(old.preempt_buffer_minutes, 15);
        assert!(old.priority_games.is_empty());

        for seconds in [0, 60, 120, 300, 3600] {
            let settings = old
                .patched(&json!({"priority_probe_interval_seconds": seconds}))
                .unwrap();
            assert_eq!(settings.priority_probe_interval_seconds, seconds);
            let restored = Settings::from_saved(serde_json::to_value(settings).unwrap()).unwrap();
            assert_eq!(restored.priority_probe_interval_seconds, seconds);
        }
        for minutes in [0, 15, 240] {
            let settings = old
                .patched(&json!({"preempt_buffer_minutes": minutes}))
                .unwrap();
            assert_eq!(settings.preempt_buffer_minutes, minutes);
            let restored = Settings::from_saved(serde_json::to_value(settings).unwrap()).unwrap();
            assert_eq!(restored.preempt_buffer_minutes, minutes);
        }
        for invalid in [json!(1), json!(59), json!(3601), json!(-1), json!("120")] {
            assert!(
                old.patched(&json!({"priority_probe_interval_seconds": invalid}))
                    .is_err()
            );
            assert!(
                Settings::from_saved(json!({"priority_probe_interval_seconds": invalid})).is_err()
            );
        }
        for invalid in [json!(241), json!(-1), json!("15")] {
            assert!(
                old.patched(&json!({"preempt_buffer_minutes": invalid}))
                    .is_err()
            );
            assert!(Settings::from_saved(json!({"preempt_buffer_minutes": invalid})).is_err());
        }
    }

    #[test]
    fn old_settings_default_automatic_types_off_and_patches_preserve_them() {
        let settings = Settings::from_saved(json!({"games_to_watch":["Rust"]})).unwrap();
        assert!(!settings.auto_mine_badges && !settings.auto_mine_emotes);
        let settings = settings.patched(&json!({"auto_mine_emotes":true})).unwrap();
        let settings = settings.patched(&json!({"auto_mine_badges":true})).unwrap();
        assert!(settings.auto_mine_badges && settings.auto_mine_emotes);
        assert_eq!(settings.games_to_watch, ["Rust"]);
        let restored = Settings::from_saved(serde_json::to_value(&settings).unwrap()).unwrap();
        assert!(restored == settings);
        assert!(
            settings
                .patched(&json!({"auto_mine_badges":"true"}))
                .is_err()
        );
    }

    #[test]
    fn hide_selected_games_defaults_off_and_preserves_explicit_choices() {
        assert!(!Settings::default().inventory_filters.hide_selected_games);
        let old = Settings::from_saved(json!({"games_to_watch":["Rust"],
            "inventory_filters":{"show_benefit_emote":false}}))
        .unwrap();
        assert!(!old.inventory_filters.hide_selected_games);
        assert!(!old.inventory_filters.show_benefit_emote);
        for enabled in [true, false] {
            let saved = old
                .patched(&json!({"inventory_filters":{"hide_selected_games":enabled}}))
                .unwrap();
            let restored = Settings::from_saved(serde_json::to_value(&saved).unwrap()).unwrap();
            assert_eq!(restored.inventory_filters.hide_selected_games, enabled);
            assert!(!restored.inventory_filters.show_benefit_emote);
            assert_eq!(restored.games_to_watch, ["Rust"]);
        }
        assert!(
            old.patched(&json!({"inventory_filters":{"hide_selected_games":"true"}}))
                .is_err()
        );
    }

    #[test]
    fn progress_percentage_defaults_off_and_survives_settings_updates() {
        let old = Settings::from_saved(json!({"games_to_watch":["Rust"]})).unwrap();
        assert!(!old.show_progress_percentage);
        let enabled = old
            .patched(&json!({"show_progress_percentage":true}))
            .unwrap();
        let updated = enabled.patched(&json!({"mining_paused":true})).unwrap();
        let restored = Settings::from_saved(serde_json::to_value(&updated).unwrap()).unwrap();
        assert!(restored.show_progress_percentage);
        assert!(restored.mining_paused);
        assert_eq!(restored.games_to_watch, ["Rust"]);
        assert!(
            !restored
                .patched(&json!({"show_progress_percentage":false}))
                .unwrap()
                .show_progress_percentage
        );
        assert!(
            old.patched(&json!({"show_progress_percentage":"true"}))
                .is_err()
        );
    }

    #[test]
    fn progress_display_options_migrate_and_round_trip_independently() {
        let old = Settings::from_saved(json!({"show_progress_percentage":true})).unwrap();
        assert!(old.show_progress_time);
        assert!(!old.show_progress_countdown);
        assert!(old.show_progress_percentage);
        for percentage in [false, true] {
            for time in [false, true] {
                for countdown in [false, true] {
                    let settings = old
                        .patched(&json!({
                            "show_progress_percentage": percentage,
                            "show_progress_time": time,
                            "show_progress_countdown": countdown,
                        }))
                        .unwrap()
                        .patched(&json!({"mining_paused":true}))
                        .unwrap();
                    let restored =
                        Settings::from_saved(serde_json::to_value(settings).unwrap()).unwrap();
                    assert_eq!(restored.show_progress_percentage, percentage);
                    assert_eq!(restored.show_progress_time, time);
                    assert_eq!(restored.show_progress_countdown, countdown);
                }
            }
        }
        for field in ["show_progress_time", "show_progress_countdown"] {
            assert!(old.patched(&json!({field:"true"})).is_err());
            assert!(Settings::from_saved(json!({field:1})).is_err());
        }
    }

    #[test]
    fn progress_time_format_defaults_to_minutes_and_round_trips() {
        let old = Settings::from_saved(json!({"games_to_watch":["Rust"]})).unwrap();
        assert_eq!(old.progress_time_format, ProgressTimeFormat::Minutes);
        for format in [
            ProgressTimeFormat::HoursMinutes,
            ProgressTimeFormat::Minutes,
        ] {
            let saved = old
                .patched(&json!({"progress_time_format":format}))
                .unwrap()
                .patched(&json!({"show_progress_percentage":true}))
                .unwrap();
            let restored = Settings::from_saved(serde_json::to_value(&saved).unwrap()).unwrap();
            assert_eq!(restored.progress_time_format, format);
            assert!(restored.show_progress_percentage);
            assert_eq!(restored.games_to_watch, ["Rust"]);
        }
        for value in [json!("clock"), json!(true), json!(1), json!({})] {
            let invalid = json!({"progress_time_format":value});
            assert!(old.patched(&invalid).is_err());
            assert!(Settings::from_saved(invalid).is_err());
        }
    }

    #[test]
    fn defaults_and_partial_updates_preserve_selection() {
        let settings = Settings::default()
            .patched(
                &json!({"games_to_watch": [" Rust ", "rust", "Straße", "STRASSE"],
                "drop_name_blacklist": [" coat ", "", "COAT"],
                "inventory_filters": {"show_benefit_emote": false}}),
            )
            .unwrap();
        assert_eq!(settings.games_to_watch, ["Rust", "Straße"]);
        assert_eq!(settings.drop_name_blacklist, ["coat"]);
        assert!(settings.inventory_filters.show_benefit_badge);
        assert!(!settings.inventory_filters.show_benefit_emote);
        assert!(settings.selected("STRASSE"));
        assert!(!Settings::default().selected("Rust"));
    }

    #[test]
    fn retired_filters_are_ignored_without_resetting_display_or_mining_choices() {
        let saved = json!({
            "inventory_filters_version": 2,
            "games_to_watch": ["Rust"],
            "mining_benefits": {"EMOTE": false},
            "inventory_filters": {
                "game_name_search": [" Sea of Thieves "],
                "show_active": false, "show_upcoming": false, "show_expired": true,
                "show_finished": true, "show_only_not_linked": true, "show_benefit_other": false,
                "show_benefit_badge": false, "show_benefit_emote": false,
                "hide_selected_games": true
            }
        });
        let settings = Settings::from_saved(saved).unwrap();
        let filters = &settings.inventory_filters;
        assert_eq!(filters.game_name_search, ["Sea of Thieves"]);
        assert!(filters.hide_selected_games && filters.show_benefit_item);
        assert!(!filters.show_benefit_badge && !filters.show_benefit_emote);
        assert_eq!(settings.games_to_watch, ["Rust"]);
        assert!(!settings.mining_benefits["EMOTE"]);
        let encoded = serde_json::to_value(&settings).unwrap();
        assert!(encoded.get("inventory_filters_version").is_none());
        assert_eq!(encoded["inventory_filters"].as_object().unwrap().len(), 5);
        assert!(Settings::from_saved(encoded).unwrap() == settings);
        let patched = settings
            .patched(&json!({
                "inventory_filters_version": 999,
                "inventory_filters": {"show_only_not_linked": true, "show_benefit_other": true}
            }))
            .unwrap();
        assert!(patched == settings);
    }

    #[test]
    fn invalid_patches_are_rejected_without_echoing_input() {
        for patch in [
            json!({"connection_quality": 0}),
            json!({"connection_quality": 7}),
            json!({"minimum_refresh_interval_minutes": 0}),
            json!({"games_to_watch": "Rust"}),
            json!({"proxy": "http://secret@example.invalid/path"}),
            json!({"inventory_filters": {"show_benefit_badge": "yes"}}),
        ] {
            assert_eq!(
                Settings::default()
                    .patched(&patch)
                    .err()
                    .unwrap()
                    .to_string(),
                "invalid_settings"
            );
        }
    }

    #[test]
    fn unknown_saved_fields_never_reach_serialization() {
        let settings = Settings::from_saved(json!({
            "language": "old", "dark_mode": true,
            "telegram_bot_token": "secret", "telegram_chat_id": "123",
            "games_to_watch": ["Rust"]
        }))
        .unwrap();
        let encoded = serde_json::to_string(&settings).unwrap();
        assert!(!encoded.contains("secret"));
        assert!(!encoded.contains("telegram"));
        assert!(!encoded.contains("language"));
        assert!(settings.selected("Rust"));
    }

    #[test]
    fn partial_saved_benefit_maps_merge_defaults_and_remain_editable() {
        let settings =
            Settings::from_saved(json!({"mining_benefits":{"EMOTE":false,"retired":true}}))
                .unwrap();
        assert!(!settings.mining_benefits["EMOTE"]);
        assert!(settings.mining_benefits["DIRECT_ENTITLEMENT"]);
        assert_eq!(settings.mining_benefits.len(), 4);
        let updated = settings
            .patched(&json!({"mining_benefits":{"BADGE":false}}))
            .unwrap();
        assert!(!updated.mining_benefits["BADGE"]);
        assert!(!updated.mining_benefits["EMOTE"]);
        assert!(updated.mining_benefits["UNKNOWN"]);
    }

    #[test]
    fn mining_hours_and_timed_pause_validate_and_patch() {
        let daytime = MiningHours {
            enabled: true,
            start: "08:00".into(),
            end: "22:00".into(),
        };
        assert!(daytime.valid());
        assert!(daytime.allows_at(NaiveTime::from_hms_opt(8, 0, 0).unwrap()));
        assert!(daytime.allows_at(NaiveTime::from_hms_opt(15, 30, 0).unwrap()));
        assert!(!daytime.allows_at(NaiveTime::from_hms_opt(22, 0, 0).unwrap()));
        assert!(!daytime.allows_at(NaiveTime::from_hms_opt(7, 59, 0).unwrap()));

        let overnight = MiningHours {
            enabled: true,
            start: "22:00".into(),
            end: "08:00".into(),
        };
        assert!(overnight.allows_at(NaiveTime::from_hms_opt(23, 0, 0).unwrap()));
        assert!(overnight.allows_at(NaiveTime::from_hms_opt(7, 59, 0).unwrap()));
        assert!(!overnight.allows_at(NaiveTime::from_hms_opt(8, 0, 0).unwrap()));
        assert!(!overnight.allows_at(NaiveTime::from_hms_opt(12, 0, 0).unwrap()));

        let equal = MiningHours {
            enabled: true,
            start: "08:00".into(),
            end: "08:00".into(),
        };
        assert!(equal.allows_at(NaiveTime::from_hms_opt(12, 0, 0).unwrap()));

        for bad in ["8:00", "24:00", "08:60", "ab:cd", ""] {
            assert!(
                Settings::default()
                    .patched(&json!({"mining_hours": {"enabled": true, "start": bad}}))
                    .is_err()
            );
        }

        let until: DateTime<Utc> = "2030-01-01T12:00:00Z".parse().unwrap();
        let paused = Settings::default()
            .patched(&json!({
                "mining_paused_until": until,
                "mining_hours": {"enabled": true, "start": "09:00"},
                "prefer_followed_channels": true,
                "skip_banned_channels": true,
                "enable_open_reward_campaigns": true,
            }))
            .unwrap();
        assert_eq!(paused.mining_paused_until, Some(until));
        assert!(paused.timed_pause_active(until - chrono::Duration::minutes(1)));
        assert!(!paused.timed_pause_active(until));
        assert!(paused.mining_hours.enabled);
        assert_eq!(paused.mining_hours.start, "09:00");
        assert_eq!(paused.mining_hours.end, "22:00");
        assert!(paused.prefer_followed_channels);
        assert!(paused.skip_banned_channels);
        assert!(paused.enable_open_reward_campaigns);

        let cleared = paused
            .patched(&json!({"mining_paused_until": null}))
            .unwrap();
        assert_eq!(cleared.mining_paused_until, None);
    }

    #[test]
    fn settings_index_matches_linear_lookup_across_saved_patched_and_mutated_states() {
        let saved = Settings::from_saved(json!({
            "games_to_watch": ["STRASSE", "Rust", "Apex Legends"],
            "drop_name_blacklist": ["COAT", ""]
        }))
        .unwrap();
        assert!(saved.selected("Straße"));
        assert!(saved.selected("rust"));
        assert!(!saved.selected("Unknown"));
        assert_eq!(saved.game_priority(Some("Straße")), 0);
        assert_eq!(saved.game_priority(Some("APEX LEGENDS")), 2);
        assert_eq!(saved.game_priority(Some("Unknown")), usize::MAX);
        assert_eq!(saved.folded_blacklist().unwrap().len(), 1);

        let literal = Settings {
            games_to_watch: vec!["STRASSE".into(), "Rust".into(), "Apex Legends".into()],
            drop_name_blacklist: vec!["COAT".into()],
            ..Settings::default()
        };
        assert!(saved == literal);
        assert_eq!(
            saved.game_priority(Some("Straße")),
            literal.game_priority(Some("Straße"))
        );

        let patched = saved
            .patched(&json!({"games_to_watch": ["Apex Legends", "Rust"]}))
            .unwrap();
        assert!(!patched.selected("Straße"));
        assert_eq!(patched.game_priority(Some("apex legends")), 0);
        assert_eq!(patched.game_priority(Some("rust")), 1);

        // In-place mutation must safely fall back instead of reading stale index data.
        let mut mutated = patched;
        mutated.games_to_watch = vec!["Valorant".into(), "Rust".into()];
        assert!(mutated.selected("valorant"));
        assert!(!mutated.selected("apex legends"));
        assert_eq!(mutated.game_priority(Some("rust")), 1);
    }
}
