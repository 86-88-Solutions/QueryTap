//! Ask AI with the server's team key. Each person gets a daily allowance. Prompts are built
//! from the server's store, masked again for viewers, so the app never sends captures here.

use std::collections::HashMap;
use std::sync::Mutex;

use querytap_askai::{Prompt, Request, Settings};
use serde::Serialize;

use crate::config;

const DAY_MS: u64 = 24 * 60 * 60 * 1000;

pub struct TeamKey {
    settings: Settings,
    key: Option<String>,
    daily_limit: u32,
    /// Questions asked per person on the current day.
    used: Mutex<(u64, HashMap<String, u32>)>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub model: String,
    pub daily_limit: u32,
    pub used_today: u32,
}

impl TeamKey {
    pub fn new(config: &config::AskAi) -> Result<Self, String> {
        let settings = Settings {
            kind: Some(config.kind),
            preset: String::new(),
            base_url: config.base_url.clone(),
            model: config.model.clone(),
        };
        if !settings.complete() {
            return Err("[ask_ai] needs model, and base_url for openai and local.".into());
        }
        let key = Some(config.api_key.trim().to_owned()).filter(|k| !k.is_empty());
        if settings.needs_key() && key.is_none() {
            return Err("[ask_ai] needs api_key, or set QUERYTAP_ASK_AI_KEY.".into());
        }
        Ok(Self {
            settings,
            key,
            daily_limit: config.daily_limit,
            used: Mutex::default(),
        })
    }

    /// The provider and model, for the request body a preview shows. No key.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn offer(&self, who: &str, now_ms: u64) -> Offer {
        let mut used = self.used.lock().expect("usage lock");
        roll(&mut used, now_ms);
        Offer {
            model: self.settings.model.clone(),
            daily_limit: self.daily_limit,
            used_today: used.1.get(who).copied().unwrap_or(0),
        }
    }

    /// Counts the question against `who`'s allowance, then asks.
    pub async fn ask(&self, who: &str, prompt: &Prompt, now_ms: u64) -> Result<String, String> {
        {
            let mut used = self.used.lock().expect("usage lock");
            roll(&mut used, now_ms);
            let count = used.1.entry(who.to_owned()).or_default();
            if *count >= self.daily_limit {
                return Err(format!(
                    "You used all {} questions for today on the team key. Add your own key in \
                     Settings > Ask AI, or try again tomorrow.",
                    self.daily_limit
                ));
            }
            *count += 1;
        }
        querytap_askai::ask(&self.settings, self.key.as_deref(), prompt).await
    }
}

/// Starts a new count when the UTC day changes.
fn roll(used: &mut (u64, HashMap<String, u32>), now_ms: u64) {
    let day = now_ms / DAY_MS;
    if used.0 != day {
        *used = (day, HashMap::new());
    }
}

/// The request as the app sends it.
pub fn request(args: &serde_json::Map<String, serde_json::Value>) -> Result<Request, String> {
    serde_json::from_value(args.get("request").cloned().unwrap_or_default())
        .map_err(|e| format!("request: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(limit: u32) -> TeamKey {
        TeamKey::new(&config::AskAi {
            kind: querytap_askai::Kind::Local,
            base_url: "http://127.0.0.1:9".into(),
            model: "m".into(),
            api_key: String::new(),
            daily_limit: limit,
        })
        .unwrap()
    }

    #[tokio::test]
    async fn limits_each_person_per_day() {
        let team = key(1);
        let prompt = Prompt {
            system: String::new(),
            user: String::new(),
        };
        // The first question counts even though the local runner isn't there.
        assert!(
            !team
                .ask("ann", &prompt, 0)
                .await
                .unwrap_err()
                .contains("questions")
        );
        assert!(
            team.ask("ann", &prompt, 1)
                .await
                .unwrap_err()
                .contains("all 1 questions")
        );
        assert!(
            !team
                .ask("bob", &prompt, 1)
                .await
                .unwrap_err()
                .contains("questions")
        );
        assert_eq!(team.offer("ann", 2).used_today, 1);
        assert_eq!(team.offer("ann", DAY_MS).used_today, 0, "a new day");
    }

    #[test]
    fn needs_a_key_for_hosted_providers() {
        let err = TeamKey::new(&config::AskAi {
            kind: querytap_askai::Kind::Anthropic,
            base_url: String::new(),
            model: "m".into(),
            api_key: String::new(),
            daily_limit: 5,
        })
        .err()
        .unwrap();
        assert!(err.contains("QUERYTAP_ASK_AI_KEY"));
    }
}
