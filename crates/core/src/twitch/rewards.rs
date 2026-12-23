#![forbid(unsafe_code)]

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use chrono::{DateTime, Duration as Delta, Utc};
use serde_json::Value;

use super::{TwitchClient, TwitchError, inventory::values, operations};
use crate::domain::{Benefit, Campaign, Drop, Game, number};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RewardGroupProgress {
    pub campaign_id: String,
    pub status: String,
    pub minutes: u32,
    pub grant_count: u64,
    pub next_eligible_at: Option<DateTime<Utc>>,
}

impl TwitchClient {
    pub async fn open_reward_campaigns(&self) -> Result<Vec<Campaign>, TwitchError> {
        let (campaigns, progress) = tokio::try_join!(
            self.gql_optional(operations::reward_campaigns(), Duration::from_secs(10)),
            self.gql_optional(operations::reward_progress(), Duration::from_secs(10)),
        )?;
        let Some(campaigns) = campaigns else {
            return Ok(vec![]);
        };
        let (hints, completed) = tokio::try_join!(
            self.gql_optional(operations::reward_hints(), Duration::from_secs(5)),
            self.gql_optional(
                operations::completed_reward_campaigns(),
                Duration::from_secs(5)
            ),
        )?;
        Ok(parse_open_reward_campaigns(
            &campaigns,
            progress.as_ref(),
            hints.as_ref(),
            completed.as_ref(),
            self.user_id,
            Utc::now(),
        ))
    }

    pub async fn open_reward_progress(
        &self,
    ) -> Result<Option<HashMap<String, RewardGroupProgress>>, TwitchError> {
        let response = self
            .gql_optional(operations::reward_progress(), Duration::from_secs(5))
            .await?;
        Ok(response.as_ref().map(parse_reward_progress))
    }
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.filter(|text| !text.is_empty())
}

fn parse_time(value: &Value) -> Option<DateTime<Utc>> {
    let at: DateTime<Utc> = value.as_str()?.parse().ok()?;
    at.checked_sub_signed(Delta::hours(1))?;
    at.checked_add_signed(Delta::hours(24))?;
    Some(at)
}

pub fn parse_reward_progress(response: &Value) -> HashMap<String, RewardGroupProgress> {
    let mut groups = HashMap::new();
    let Some(inventory) = response.pointer("/data/currentUser/inventory") else {
        return groups;
    };
    for campaign in values(&inventory["viewerRewardDropCampaignsInProgress"]) {
        let Some(campaign_id) = non_empty(campaign["id"].as_str()) else {
            continue;
        };
        for group in values(&campaign["rewardGroups"]) {
            let Some(group_id) = non_empty(group["id"].as_str()) else {
                continue;
            };
            let account = &group["self"];
            let minutes = account["currentMinutesWatched"]
                .as_u64()
                .map(|minutes| u32::try_from(minutes).unwrap_or(u32::MAX))
                .unwrap_or(0);
            groups.insert(
                group_id.to_owned(),
                RewardGroupProgress {
                    campaign_id: campaign_id.to_owned(),
                    status: account["status"].as_str().unwrap_or_default().to_owned(),
                    minutes,
                    grant_count: account["grantCount"].as_u64().unwrap_or(0),
                    next_eligible_at: account["nextEligibleAt"]
                        .as_str()
                        .and_then(|at| at.parse::<DateTime<Utc>>().ok()),
                },
            );
        }
    }
    groups
}

fn parse_hints(response: &Value) -> (HashMap<String, DateTime<Utc>>, HashSet<String>) {
    let mut window_ends = HashMap::new();
    let mut badge_ids = HashSet::new();
    let Some(inventory) = response.pointer("/data/currentUser/inventory") else {
        return (window_ends, badge_ids);
    };
    for campaign in values(&inventory["viewerRewardDropCampaignsInProgress"]) {
        for group in values(&campaign["rewardGroups"]) {
            let Some(group_id) = non_empty(group["id"].as_str()) else {
                continue;
            };
            if let Some(expires_at) = group["self"]["currentWindow"]["expiresAt"].as_str()
                && let Ok(at) = expires_at.parse::<DateTime<Utc>>()
            {
                window_ends.insert(group_id.to_owned(), at);
            }
            for reward in values(&group["rewards"]) {
                if reward["dropDetail"]["badge"].is_object()
                    && let Some(reward_id) = non_empty(reward["id"].as_str())
                {
                    badge_ids.insert(reward_id.to_owned());
                }
            }
        }
    }
    (window_ends, badge_ids)
}

fn parse_completed(response: &Value) -> HashSet<String> {
    let mut ids = HashSet::new();
    let Some(records) = response.pointer("/data/currentUser/inventory/completedRewardCampaigns")
    else {
        return ids;
    };
    for record in values(records) {
        if record["status"].as_str() == Some("COMPLETED")
            && let Some(id) = non_empty(record["id"].as_str())
        {
            ids.insert(id.to_owned());
        }
    }
    ids
}

struct GroupData<'a> {
    id: &'a str,
    game: Game,
    goal: u64,
    rewards: &'a [Value],
}

struct Evaluation {
    minutes: u32,
    claimed: bool,
    wait_until: Option<DateTime<Utc>>,
    claim_id: Option<String>,
    // Lower ranks are preferable: claimable, active, waiting, unstarted, spent.
    rank: u8,
}

fn evaluate_group(
    group: &GroupData<'_>,
    (starts_at, ends_at): (DateTime<Utc>, DateTime<Utc>),
    now: DateTime<Utc>,
    progress: Option<&RewardGroupProgress>,
    window_end: Option<DateTime<Utc>>,
    user_id: u64,
) -> Evaluation {
    let full_minutes = group.goal as u32;
    let needed = Delta::minutes(group.goal as i64);
    let unfinishable = ends_at.signed_duration_since(now.max(starts_at)) < needed;
    let Some(progress) = progress else {
        return Evaluation {
            minutes: 0,
            claimed: false,
            wait_until: unfinishable.then_some(ends_at),
            claim_id: None,
            rank: if unfinishable { 4 } else { 3 },
        };
    };
    match progress.status.as_str() {
        "CLAIMABLE" => Evaluation {
            minutes: full_minutes,
            claimed: false,
            wait_until: None,
            claim_id: Some(format!("{user_id}#{}#{}", progress.campaign_id, group.id)),
            rank: 0,
        },
        "IN_PROGRESS" => {
            let minutes = progress.minutes.min(full_minutes);
            if u64::from(minutes) < group.goal {
                Evaluation {
                    minutes,
                    claimed: false,
                    wait_until: unfinishable.then_some(ends_at),
                    claim_id: None,
                    rank: if unfinishable {
                        4
                    } else if minutes > 0 {
                        1
                    } else {
                        3
                    },
                }
            } else if window_end.is_some_and(|window_end| {
                window_end > now.max(starts_at)
                    && ends_at.signed_duration_since(window_end) >= needed
            }) {
                Evaluation {
                    minutes: 0,
                    claimed: false,
                    wait_until: window_end,
                    claim_id: None,
                    rank: 2,
                }
            } else {
                Evaluation {
                    minutes: full_minutes,
                    claimed: true,
                    wait_until: None,
                    claim_id: None,
                    rank: 4,
                }
            }
        }
        "CLAIMED" | "FULFILLED" => {
            if let Some(next) = progress.next_eligible_at
                && next > now.max(starts_at)
                && ends_at.signed_duration_since(next) >= needed
            {
                Evaluation {
                    minutes: 0,
                    claimed: false,
                    wait_until: Some(next),
                    claim_id: None,
                    rank: 2,
                }
            } else {
                Evaluation {
                    minutes: full_minutes,
                    claimed: true,
                    wait_until: None,
                    claim_id: None,
                    rank: 4,
                }
            }
        }
        _ => {
            let minutes = progress.minutes.min(full_minutes);
            Evaluation {
                minutes,
                claimed: false,
                wait_until: unfinishable.then_some(ends_at),
                claim_id: None,
                rank: if unfinishable {
                    4
                } else if minutes > 0 {
                    1
                } else {
                    3
                },
            }
        }
    }
}

pub fn parse_open_reward_campaigns(
    campaigns: &Value,
    progress: Option<&Value>,
    hints: Option<&Value>,
    completed: Option<&Value>,
    user_id: u64,
    now: DateTime<Utc>,
) -> Vec<Campaign> {
    let (window_ends, badge_ids) = hints.map(parse_hints).unwrap_or_default();
    let completed_ids = completed.map(parse_completed).unwrap_or_default();
    let progress = progress.map(parse_reward_progress).unwrap_or_default();
    let Some(records) = campaigns.pointer("/data/rewardCampaignsAvailableToUser") else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for campaign in values(records) {
        let Some(raw_id) = non_empty(campaign["id"].as_str()) else {
            continue;
        };
        let Some(name) = non_empty(campaign["name"].as_str()) else {
            continue;
        };
        if campaign["isSitewide"].as_bool() != Some(true) {
            continue;
        }
        let status = campaign["status"].as_str().unwrap_or_default();
        if status == "EXPIRED" {
            continue;
        }
        let Some(starts_at) = parse_time(&campaign["startsAt"]) else {
            continue;
        };
        let Some(ends_at) = parse_time(&campaign["endsAt"]) else {
            continue;
        };
        if starts_at >= ends_at {
            continue;
        }

        let mut groups = Vec::new();
        for group in values(&campaign["rewardGroups"]) {
            let Some(group_id) = non_empty(group["id"].as_str()) else {
                continue;
            };
            let Some(goal) = group["unlockRequirements"]["minuteWatchedGoal"]
                .as_u64()
                .filter(|minutes| *minutes >= 1 && *minutes <= i32::MAX as u64)
            else {
                continue;
            };
            let subs = &group["unlockRequirements"]["subsGoal"];
            match subs {
                Value::Null => {}
                Value::Number(_) => {
                    if number(subs).unwrap_or(0) != 0 {
                        continue;
                    }
                }
                _ => continue,
            }
            let Some(categories) = group["categories"].as_array().filter(|c| !c.is_empty()) else {
                continue;
            };
            let Ok(game) = Game::parse(&categories[0]) else {
                continue;
            };
            let Some(rewards) = group["rewards"].as_array().filter(|r| !r.is_empty()) else {
                continue;
            };
            if rewards.iter().any(|reward| {
                non_empty(reward["id"].as_str()).is_none()
                    || non_empty(reward["name"].as_str()).is_none()
            }) {
                continue;
            }
            groups.push(GroupData {
                id: group_id,
                game,
                goal,
                rewards: rewards.as_slice(),
            });
        }

        let mut best: Option<(u8, GroupData<'_>, Evaluation)> = None;
        for group in groups {
            let group_progress = progress.get(group.id);
            let evaluation = evaluate_group(
                &group,
                (starts_at, ends_at),
                now,
                group_progress,
                window_ends.get(group.id).copied(),
                user_id,
            );
            if best
                .as_ref()
                .is_none_or(|(rank, _, _)| evaluation.rank < *rank)
            {
                best = Some((evaluation.rank, group, evaluation));
            }
        }
        let Some((_, group, evaluation)) = best else {
            continue;
        };
        let has_progress = progress.contains_key(group.id);
        let drop_starts_at = evaluation.wait_until.unwrap_or(starts_at);
        if completed_ids.contains(raw_id) {
            let actively_earnable = !evaluation.claimed && drop_starts_at <= now && has_progress;
            if !actively_earnable {
                continue;
            }
        }

        let names: Vec<&str> = group
            .rewards
            .iter()
            .filter_map(|reward| non_empty(reward["name"].as_str()))
            .collect();
        let drop_name = if names.is_empty() {
            name.to_owned()
        } else {
            names.join(", ")
        };
        let benefits: Vec<Benefit> = group
            .rewards
            .iter()
            .map(|reward| {
                let id = non_empty(reward["id"].as_str())
                    .unwrap_or_default()
                    .to_owned();
                let kind = if badge_ids.contains(&id) {
                    "BADGE"
                } else {
                    "DIRECT_ENTITLEMENT"
                };
                Benefit {
                    id,
                    name: non_empty(reward["name"].as_str())
                        .unwrap_or_default()
                        .to_owned(),
                    kind: kind.to_owned(),
                    image_url: reward["thumbnailImage"]["image1xURL"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                }
            })
            .collect();
        let drop = Drop {
            id: group.id.to_owned(),
            name: drop_name,
            starts_at: drop_starts_at,
            ends_at,
            required_minutes: group.goal as u32,
            confirmed_minutes: evaluation.minutes,
            estimated_minutes: 0,
            confirmed_at: has_progress.then_some(now),
            inventory_at: has_progress.then_some(now),
            reported_minutes: None,
            progress_disputed: false,
            claimed: evaluation.claimed,
            claimed_at: None,
            claim_id: evaluation.claim_id,
            prerequisites: Vec::new(),
            benefits,
        };
        result.push(Campaign {
            id: format!("reward:{raw_id}"),
            name: name.to_owned(),
            game: group.game,
            linked: Some(true),
            link_url: String::new(),
            starts_at,
            ends_at,
            valid: status != "EXPIRED",
            is_open_reward: true,
            allowed_channels: Vec::new(),
            drops: vec![drop],
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::twitch::tests::{gql_mock, http, session};
    use serde_json::json;
    use std::sync::Arc;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_string_contains, method, path},
    };

    fn now() -> DateTime<Utc> {
        "2026-09-26T12:00:00Z".parse().unwrap()
    }

    fn reward_json(id: &str) -> Value {
        json!({"id":id,"name":format!("Name {id}"),"thumbnailImage":{"image1xURL":"https://img/thumb.png"}})
    }

    fn group_json(id: &str, goal: u64, subs: Value, rewards: Vec<Value>) -> Value {
        json!({
            "id":id,
            "unlockRequirements":{"minuteWatchedGoal":goal,"subsGoal":subs},
            "categories":[{"id":"1","displayName":"Rust","slug":"rust","boxArtURL":"https://img/rust.png"}],
            "rewards":rewards,
        })
    }

    fn campaign_at(id: &str, sitewide: bool, groups: Vec<Value>, now: DateTime<Utc>) -> Value {
        json!({
            "id":id,"name":format!("Campaign {id}"),"status":"ACTIVE",
            "startsAt":(now - Delta::hours(1)).to_rfc3339(),
            "endsAt":(now + Delta::hours(8)).to_rfc3339(),
            "isSitewide":sitewide,"rewardGroups":groups,
        })
    }

    fn campaigns_response(campaigns: Vec<Value>) -> Value {
        json!({"data":{"rewardCampaignsAvailableToUser":campaigns}})
    }

    fn progress_record(campaign_id: &str, groups: Vec<Value>) -> Value {
        json!({"id":campaign_id,"rewardGroups":groups})
    }

    fn progress_group(
        id: &str,
        status: &str,
        minutes: u64,
        grants: u64,
        next: Option<DateTime<Utc>>,
    ) -> Value {
        let next = next.map(|at| json!(at.to_rfc3339())).unwrap_or(Value::Null);
        json!({"id":id,"self":{"status":status,"currentMinutesWatched":minutes,
            "grantCount":grants,"nextEligibleAt":next}})
    }

    fn hints_group(id: &str, window_end: Option<DateTime<Utc>>, badges: &[&str]) -> Value {
        let expires = window_end
            .map(|at| json!(at.to_rfc3339()))
            .unwrap_or(Value::Null);
        let rewards: Vec<Value> = badges
            .iter()
            .map(|badge| json!({"id":badge,"dropDetail":{"badge":{"setID":"set"}}}))
            .collect();
        json!({"id":id,"self":{"currentWindow":{"expiresAt":expires}},"rewards":rewards})
    }

    fn progress_response(records: Vec<Value>) -> Value {
        json!({"data":{"currentUser":{"inventory":{"viewerRewardDropCampaignsInProgress":records}}}})
    }

    fn hints_response(records: Vec<Value>) -> Value {
        json!({"data":{"currentUser":{"inventory":{"viewerRewardDropCampaignsInProgress":records}}}})
    }

    fn completed_response(records: Vec<Value>) -> Value {
        json!({"data":{"currentUser":{"inventory":{"completedRewardCampaigns":records}}}})
    }

    async fn mount(
        server: &MockServer,
        campaigns: Value,
        progress: Value,
        hints: Value,
        completed: Value,
    ) {
        gql_mock(server, move |query| {
            match query["operationName"].as_str().unwrap_or_default() {
                "RewardCampaigns" => campaigns.clone(),
                "RewardCampaignProgress" => progress.clone(),
                "RewardCampaignHints" => hints.clone(),
                "CompletedRewardCampaigns" => completed.clone(),
                _ => json!({"data":{}}),
            }
        })
        .await;
    }

    #[test]
    fn filters_non_sitewide_expired_sub_only_and_malformed_groups() {
        let now = now();
        let valid = group_json("good", 30, Value::Null, vec![reward_json("r-good")]);
        let mut expired = campaign_at("expired", true, vec![valid.clone()], now);
        expired["status"] = json!("EXPIRED");
        let mut overflow = campaign_at("overflow", true, vec![valid.clone()], now);
        overflow["endsAt"] = json!(DateTime::<Utc>::MAX_UTC.to_rfc3339());
        let mut equal_dates = campaign_at("equal", true, vec![valid.clone()], now);
        equal_dates["endsAt"] = equal_dates["startsAt"].clone();
        let subs_only = group_json("sub", 30, json!(5), vec![reward_json("r-sub")]);
        let mut no_categories = group_json("no-cat", 30, Value::Null, vec![reward_json("r-nocat")]);
        no_categories["categories"] = json!([]);
        let bad_name = group_json(
            "bad-name",
            30,
            Value::Null,
            vec![json!({"id":"","name":"Empty"})],
        );
        let mut mixed = vec![
            group_json("", 30, Value::Null, vec![reward_json("r-empty")]),
            group_json("zero", 0, Value::Null, vec![reward_json("r-zero")]),
            group_json(
                "huge",
                i32::MAX as u64 + 1,
                Value::Null,
                vec![reward_json("r-huge")],
            ),
            no_categories,
            group_json("no-rewards", 30, Value::Null, vec![]),
            bad_name,
            valid.clone(),
        ];
        let campaigns = vec![
            campaign_at("offsite", false, vec![valid.clone()], now),
            expired,
            overflow,
            equal_dates,
            campaign_at("sub-only", true, vec![subs_only], now),
        ];
        mixed.push(valid);
        let mut all = campaigns;
        all.push(campaign_at("valid", true, mixed, now));
        let response = campaigns_response(all);
        let parsed = parse_open_reward_campaigns(&response, None, None, None, 42, now);
        assert_eq!(parsed.len(), 1, "{parsed:?}");
        assert_eq!(parsed[0].id, "reward:valid");
        assert_eq!(parsed[0].drops.len(), 1);
        assert_eq!(parsed[0].drops[0].id, "good");
        assert!(parsed[0].is_open_reward);
        assert_eq!(parsed[0].linked, Some(true));
        assert_eq!(parsed[0].link_url, "");
        assert!(parsed[0].valid);
        assert!(parsed[0].allowed_channels.is_empty());
        assert_eq!(parsed[0].game.name, "Rust");
    }

    #[test]
    fn maps_in_progress_minutes_badge_hints_and_claimable_claim_id() {
        let now = now();
        let active = group_json(
            "active-group",
            60,
            Value::Null,
            vec![reward_json("badge-reward")],
        );
        let claimable = group_json("claim-group", 45, Value::Null, vec![reward_json("plain")]);
        let campaigns = campaigns_response(vec![
            campaign_at("watching", true, vec![active], now),
            campaign_at("ready", true, vec![claimable], now),
        ]);
        let progress = progress_response(vec![
            progress_record(
                "watching-campaign",
                vec![progress_group("active-group", "IN_PROGRESS", 25, 2, None)],
            ),
            progress_record(
                "ready-campaign",
                vec![progress_group("claim-group", "CLAIMABLE", 60, 7, None)],
            ),
        ]);
        let hints = hints_response(vec![json!({
            "rewardGroups": [
                hints_group("active-group", None, &["badge-reward"]),
                hints_group("claim-group", None, &[]),
            ]
        })]);
        let parsed =
            parse_open_reward_campaigns(&campaigns, Some(&progress), Some(&hints), None, 42, now);
        assert_eq!(parsed.len(), 2);
        let watching = parsed
            .iter()
            .find(|campaign| campaign.id == "reward:watching")
            .unwrap();
        let drop = &watching.drops[0];
        assert_eq!(drop.id, "active-group");
        assert_eq!(drop.name, "Name badge-reward");
        assert_eq!(drop.required_minutes, 60);
        assert_eq!(drop.confirmed_minutes, 25);
        assert_eq!(drop.confirmed_at, Some(now));
        assert_eq!(drop.starts_at, now - Delta::hours(1));
        assert!(!drop.claimed);
        assert!(drop.claim_id.is_none());
        assert_eq!(drop.benefits[0].id, "badge-reward");
        assert_eq!(drop.benefits[0].kind, "BADGE");
        assert_eq!(drop.benefits[0].image_url, "https://img/thumb.png");

        let ready = parsed
            .iter()
            .find(|campaign| campaign.id == "reward:ready")
            .unwrap();
        let drop = &ready.drops[0];
        assert_eq!(drop.required_minutes, 45);
        assert_eq!(drop.confirmed_minutes, 45);
        assert!(!drop.claimed);
        assert_eq!(
            drop.claim_id.as_deref(),
            Some("42#ready-campaign#claim-group")
        );
        assert_eq!(drop.benefits[0].kind, "DIRECT_ENTITLEMENT");
    }

    #[test]
    fn repeat_windows_wait_for_eligibility_or_mark_claimed() {
        let now = now();
        let group = group_json("repeat", 60, Value::Null, vec![reward_json("r")]);
        let next = now + Delta::hours(2);
        let window_end = now + Delta::hours(3);
        let campaigns = campaigns_response(vec![campaign_at("c", true, vec![group.clone()], now)]);

        let progress = progress_response(vec![progress_record(
            "p",
            vec![progress_group("repeat", "CLAIMED", 60, 1, Some(next))],
        )]);
        let parsed = parse_open_reward_campaigns(&campaigns, Some(&progress), None, None, 42, now);
        assert_eq!(parsed[0].drops[0].starts_at, next);
        assert!(!parsed[0].drops[0].claimed);
        assert_eq!(parsed[0].drops[0].confirmed_minutes, 0);

        let mut short = campaign_at("c", true, vec![group.clone()], now);
        short["endsAt"] = json!((now + Delta::minutes(30)).to_rfc3339());
        let progress = progress_response(vec![progress_record(
            "p",
            vec![progress_group("repeat", "FULFILLED", 60, 1, None)],
        )]);
        let parsed = parse_open_reward_campaigns(
            &campaigns_response(vec![short]),
            Some(&progress),
            None,
            None,
            42,
            now,
        );
        assert!(parsed[0].drops[0].claimed);
        assert_eq!(parsed[0].drops[0].confirmed_minutes, 60);
        assert_eq!(parsed[0].drops[0].starts_at, now - Delta::hours(1));

        let progress = progress_response(vec![progress_record(
            "p",
            vec![progress_group("repeat", "IN_PROGRESS", 60, 1, None)],
        )]);
        let hints = hints_response(vec![json!({
            "rewardGroups": [hints_group("repeat", Some(window_end), &[])]
        })]);
        let parsed =
            parse_open_reward_campaigns(&campaigns, Some(&progress), Some(&hints), None, 42, now);
        assert_eq!(parsed[0].drops[0].starts_at, window_end);
        assert!(!parsed[0].drops[0].claimed);
        assert_eq!(parsed[0].drops[0].confirmed_minutes, 0);
    }

    #[test]
    fn completed_campaigns_are_filtered_unless_actively_earnable() {
        let now = now();
        let campaigns = campaigns_response(vec![
            campaign_at(
                "finished",
                true,
                vec![group_json(
                    "g-finished",
                    60,
                    Value::Null,
                    vec![reward_json("r1")],
                )],
                now,
            ),
            campaign_at(
                "again",
                true,
                vec![group_json(
                    "g-again",
                    60,
                    Value::Null,
                    vec![reward_json("r2")],
                )],
                now,
            ),
            campaign_at(
                "listed",
                true,
                vec![group_json(
                    "g-listed",
                    60,
                    Value::Null,
                    vec![reward_json("r3")],
                )],
                now,
            ),
        ]);
        let progress = progress_response(vec![progress_record(
            "again",
            vec![progress_group("g-again", "IN_PROGRESS", 10, 1, None)],
        )]);
        let completed = completed_response(vec![
            json!({"id":"finished","status":"COMPLETED"}),
            json!({"id":"again","status":"COMPLETED"}),
            json!({"id":"listed","status":"IN_PROGRESS"}),
        ]);
        let parsed = parse_open_reward_campaigns(
            &campaigns,
            Some(&progress),
            None,
            Some(&completed),
            42,
            now,
        );
        let ids: Vec<_> = parsed.iter().map(|campaign| campaign.id.as_str()).collect();
        assert_eq!(ids, ["reward:again", "reward:listed"]);
    }

    #[test]
    fn best_usable_group_ranks_claimable_active_waiting_unstarted_completed() {
        let now = now();
        let next = now + Delta::hours(2);
        let ids = ["claimable", "active", "waiting", "unstarted", "completed"];
        let groups: Vec<Value> = ids
            .iter()
            .map(|id| group_json(id, 60, Value::Null, vec![reward_json(&format!("r-{id}"))]))
            .collect();
        let progress = progress_response(vec![progress_record(
            "p",
            vec![
                progress_group("claimable", "CLAIMABLE", 60, 1, None),
                progress_group("active", "IN_PROGRESS", 5, 1, None),
                progress_group("waiting", "CLAIMED", 60, 1, Some(next)),
                progress_group("completed", "FULFILLED", 60, 1, None),
            ],
        )]);

        for (offset, expected) in [
            (0, "claimable"),
            (1, "active"),
            (2, "waiting"),
            (3, "unstarted"),
        ] {
            let selection = groups[offset..].to_vec();
            let campaigns = campaigns_response(vec![campaign_at("all", true, selection, now)]);
            let parsed =
                parse_open_reward_campaigns(&campaigns, Some(&progress), None, None, 42, now);
            assert_eq!(parsed.len(), 1);
            assert_eq!(parsed[0].drops[0].id, expected, "offset {offset}");
        }
    }

    #[tokio::test]
    async fn open_reward_progress_maps_group_records_and_tolerates_failures() {
        let server = MockServer::start().await;
        let next = Utc::now() + Delta::hours(2);
        let progress = progress_response(vec![progress_record(
            "account-campaign",
            vec![progress_group("group-1", "CLAIMED", 37, 3, Some(next))],
        )]);
        gql_mock(&server, move |query| {
            assert_eq!(query["operationName"], "RewardCampaignProgress");
            progress.clone()
        })
        .await;
        let client = TwitchClient::new(Arc::new(http(&server)), &session());
        let groups = client.open_reward_progress().await.unwrap().unwrap();
        let group = &groups["group-1"];
        assert_eq!(group.campaign_id, "account-campaign");
        assert_eq!(group.status, "CLAIMED");
        assert_eq!(group.minutes, 37);
        assert_eq!(group.grant_count, 3);
        assert_eq!(group.next_eligible_at, Some(next));

        let server = MockServer::start().await;
        gql_mock(&server, |_| json!({"errors":[{"message":"unknown field"}]})).await;
        let client = TwitchClient::new(Arc::new(http(&server)), &session());
        assert_eq!(client.open_reward_progress().await.unwrap(), None);
    }

    #[tokio::test]
    async fn optional_gql_failures_degrade_to_empty_and_auth_errors_propagate() {
        let server = MockServer::start().await;
        let failure = json!({"errors":[{"message":"unknown field"}]});
        mount(
            &server,
            campaigns_response(vec![]),
            failure.clone(),
            failure.clone(),
            failure,
        )
        .await;
        let client = TwitchClient::new(Arc::new(http(&server)), &session());
        assert!(client.open_reward_campaigns().await.unwrap().is_empty());

        let server = MockServer::start().await;
        gql_mock(&server, |_| json!({"errors":[{"message":"unknown field"}]})).await;
        let client = TwitchClient::new(Arc::new(http(&server)), &session());
        assert!(client.open_reward_campaigns().await.unwrap().is_empty());

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/gql"))
            .and(body_string_contains(
                "\"operationName\":\"RewardCampaignHints\"",
            ))
            .respond_with(ResponseTemplate::new(503))
            .with_priority(1)
            .mount(&server)
            .await;
        mount(
            &server,
            campaigns_response(vec![]),
            progress_response(vec![]),
            hints_response(vec![]),
            completed_response(vec![]),
        )
        .await;
        let client = TwitchClient::new(Arc::new(http(&server)), &session());
        assert!(client.open_reward_campaigns().await.unwrap().is_empty());

        let server = MockServer::start().await;
        gql_mock(&server, |_| json!({"errors":[{"message":"Unauthorized"}]})).await;
        let client = TwitchClient::new(Arc::new(http(&server)), &session());
        assert!(matches!(
            client.open_reward_campaigns().await,
            Err(TwitchError::Unauthorized)
        ));
        assert_eq!(
            client.open_reward_progress().await,
            Err(TwitchError::Unauthorized)
        );
    }
}
