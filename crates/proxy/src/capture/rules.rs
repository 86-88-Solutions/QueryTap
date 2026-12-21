//! Masking rules: a match, an action and a scope. They run in the proxy, before anything is
//! reported, so a masked value never reaches the store.

use regex::Regex;
use serde::{Deserialize, Serialize};

use super::{MASK, MaskMode};

/// What a listener hides, as saved in settings. Settings from before rules had two lists,
/// `columns` and `patterns`; [`MaskConfig::normalized`] turns them into rules that mask the same
/// values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaskConfig {
    #[serde(default)]
    pub mode: MaskMode,
    #[serde(default)]
    pub rules: Vec<MaskRule>,
    /// Column words from before rules. Read only, never written.
    #[serde(default, skip_serializing)]
    pub columns: Vec<String>,
    /// Value patterns from before rules. Read only, never written.
    #[serde(default, skip_serializing)]
    pub patterns: Vec<String>,
    /// The key for keyed hashes. The store keeps it apart, so readers of the settings never see
    /// it.
    #[serde(skip)]
    pub hash_key: Option<[u8; 32]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaskRule {
    /// Shown in the rule list and the test box. The match is shown when it is empty.
    #[serde(default)]
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(rename = "match")]
    pub on: Match,
    #[serde(default)]
    pub action: Action,
    /// Listener ids the rule applies to. Empty: all listeners.
    #[serde(default)]
    pub listeners: Vec<u64>,
}

fn yes() -> bool {
    true
}

/// What a rule looks for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Match {
    /// A value compared with, assigned to or inserted into a column of this name, ignoring case.
    ColumnEquals(String),
    /// Like `ColumnEquals`, for column names that contain the text.
    ColumnContains(String),
    /// Like `ColumnEquals`, for column names the regular expression finds.
    ColumnRegex(String),
    /// Values the regular expression finds.
    ValueRegex(String),
    /// Values of a well-known kind, such as card numbers.
    Preset(Preset),
    /// Every value of a statement with a comment or request tag that contains the text,
    /// ignoring case. With Drop, the statement is not reported at all.
    Comment(String),
}

/// What happens to a matched value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// `***`.
    #[default]
    Mask,
    /// `***` and the last four characters.
    KeepLast4,
    /// A short keyed hash, so equal values still group together.
    Hash,
    /// The whole statement is not reported.
    Drop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    Email,
    /// 13 to 19 digits that pass the Luhn check.
    Card,
    /// An IBAN that passes the mod-97 check.
    Iban,
    Jwt,
    /// AWS access key ids, Google API keys and Azure storage account keys.
    CloudKey,
    /// Phone numbers written with a country code or separators.
    Phone,
    UsSsn,
    UkNino,
}

impl Preset {
    pub const ALL: [Preset; 8] = [
        Preset::Email,
        Preset::Card,
        Preset::Iban,
        Preset::Jwt,
        Preset::CloudKey,
        Preset::Phone,
        Preset::UsSsn,
        Preset::UkNino,
    ];

    fn regex(self) -> &'static str {
        match self {
            Preset::Email => r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}",
            Preset::Card => r"\b\d(?:[ -]?\d){12,18}\b",
            Preset::Iban => r"\b[A-Z]{2}\d{2}(?: ?[A-Z0-9]){11,30}\b",
            Preset::Jwt => r"\beyJ[A-Za-z0-9_-]{5,}\.eyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]*",
            Preset::CloudKey => {
                r"\b(?:AKIA|ASIA)[A-Z0-9]{16}\b|\bAIza[0-9A-Za-z_-]{35}\b|AccountKey=[A-Za-z0-9+/=]{40,}"
            }
            Preset::Phone => {
                r"(?:\+\d{1,3}[ .-]?)?(?:\(\d{1,4}\)[ .-]?|\d{1,4}[ .-])\d{2,4}[ .-]\d{3,4}\b|\+\d{8,15}\b"
            }
            Preset::UsSsn => r"\b\d{3}-\d{2}-\d{4}\b",
            Preset::UkNino => {
                r"(?i)\b[A-CEGHJ-PR-TW-Z][A-CEGHJ-NPR-TW-Z] ?\d{2} ?\d{2} ?\d{2} ?[A-D]\b"
            }
        }
    }

    /// Checks a candidate the regular expression found.
    fn valid(self, found: &str) -> bool {
        match self {
            Preset::Card => luhn(found),
            Preset::Iban => iban(found),
            Preset::UsSsn => ssn(found),
            Preset::UkNino => {
                let prefix: String = found.chars().take(2).collect::<String>().to_uppercase();
                !["BG", "GB", "NK", "KN", "TN", "NT", "ZZ"].contains(&prefix.as_str())
            }
            _ => true,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Preset::Email => "Email address",
            Preset::Card => "Card number",
            Preset::Iban => "IBAN",
            Preset::Jwt => "JWT",
            Preset::CloudKey => "Cloud access key",
            Preset::Phone => "Phone number",
            Preset::UsSsn => "US Social Security number",
            Preset::UkNino => "UK National Insurance number",
        }
    }
}

fn luhn(text: &str) -> bool {
    let digits: Vec<u32> = text.chars().filter_map(|c| c.to_digit(10)).collect();
    if !(13..=19).contains(&digits.len()) {
        return false;
    }
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| {
            if i % 2 == 1 {
                let d = d * 2;
                if d > 9 { d - 9 } else { d }
            } else {
                d
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

fn iban(text: &str) -> bool {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if !(15..=34).contains(&compact.len()) {
        return false;
    }
    let (head, tail) = compact.split_at(4);
    let mut rest = 0u32;
    for c in tail.chars().chain(head.chars()) {
        let value = match c.to_digit(36) {
            Some(v) => v,
            None => return false,
        };
        for d in value.to_string().chars() {
            rest = (rest * 10 + d.to_digit(10).unwrap_or(0)) % 97;
        }
    }
    rest == 1
}

fn ssn(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    let [area, group, serial] = parts[..] else {
        return false;
    };
    area != "000" && area != "666" && !area.starts_with('9') && group != "00" && serial != "0000"
}

impl Default for MaskConfig {
    /// The rules a new store starts with: common secret and personal column names, and long
    /// digit runs that look like card numbers.
    fn default() -> Self {
        let mut rules: Vec<MaskRule> = [
            "password", "passwd", "secret", "token", "api_key", "email", "ssn", "card",
        ]
        .into_iter()
        .map(|w| MaskRule::new(Match::ColumnContains(w.into())))
        .collect();
        rules.push(MaskRule::new(Match::ValueRegex(
            r"\b(?:\d[ -]?){13,19}\b".into(),
        )));
        Self {
            mode: MaskMode::Rules,
            rules,
            columns: Vec::new(),
            patterns: Vec::new(),
            hash_key: None,
        }
    }
}

impl MaskRule {
    pub fn new(on: Match) -> Self {
        Self {
            name: String::new(),
            enabled: true,
            on,
            action: Action::Mask,
            listeners: Vec::new(),
        }
    }

    /// The name, or a description of the match.
    pub fn label(&self) -> String {
        if !self.name.is_empty() {
            return self.name.clone();
        }
        match &self.on {
            Match::ColumnEquals(c) => format!("Column is {c}"),
            Match::ColumnContains(c) => format!("Column contains {c}"),
            Match::ColumnRegex(r) => format!("Column matches {r}"),
            Match::ValueRegex(r) => format!("Value matches {r}"),
            Match::Preset(p) => p.label().into(),
            Match::Comment(c) => format!("Comment contains {c}"),
        }
    }

    fn applies_to(&self, listener: Option<u64>) -> bool {
        self.enabled
            && (self.listeners.is_empty() || listener.is_none_or(|l| self.listeners.contains(&l)))
    }
}

impl MaskConfig {
    /// Turns the lists from before rules into rules, after the rules already there.
    pub fn normalized(mut self) -> Self {
        let columns = std::mem::take(&mut self.columns);
        let patterns = std::mem::take(&mut self.patterns);
        self.rules.extend(
            columns
                .into_iter()
                .map(|c| MaskRule::new(Match::ColumnContains(c))),
        );
        self.rules.extend(
            patterns
                .into_iter()
                .map(|p| MaskRule::new(Match::ValueRegex(p))),
        );
        self
    }

    pub fn validate(&self) -> Result<(), String> {
        for rule in &self.rules {
            match &rule.on {
                Match::ColumnRegex(r) | Match::ValueRegex(r) => {
                    Regex::new(r).map_err(|e| format!("The pattern {r} is not valid: {e}"))?;
                }
                Match::ColumnEquals(t) | Match::ColumnContains(t) | Match::Comment(t)
                    if t.trim().is_empty() =>
                {
                    return Err(format!("{}: enter the text to match.", rule.label()));
                }
                _ => {}
            }
        }
        for pattern in &self.patterns {
            Regex::new(pattern).map_err(|e| format!("The pattern {pattern} is not valid: {e}"))?;
        }
        Ok(())
    }
}

#[derive(Debug)]
enum Column {
    Equals(String),
    Contains(String),
    Regex(Regex),
}

#[derive(Debug)]
enum Value {
    Regex(Regex),
    Preset(Preset, Regex),
}

/// Rules compiled for one listener.
#[derive(Debug)]
pub(super) struct Rules {
    columns: Vec<(Column, usize)>,
    values: Vec<(Value, usize)>,
    comments: Vec<(String, usize)>,
    actions: Vec<Action>,
    labels: Vec<String>,
    key: ring::hmac::Key,
}

/// The rule listed first of two that matched, so the order of the rules decides between a
/// column rule and a value rule, as the settings say.
pub(super) fn earliest(a: Option<usize>, b: Option<usize>) -> Option<usize> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

impl Rules {
    pub(super) fn new(config: &MaskConfig, listener: Option<u64>) -> Result<Self, String> {
        let config = config.clone().normalized();
        let mut rules = Self {
            columns: Vec::new(),
            values: Vec::new(),
            comments: Vec::new(),
            actions: Vec::new(),
            labels: Vec::new(),
            key: ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &config.hash_key.unwrap_or([0; 32])),
        };
        for rule in config.rules.iter().filter(|r| r.applies_to(listener)) {
            let at = rules.actions.len();
            let regex =
                |r: &str| Regex::new(r).map_err(|e| format!("The pattern {r} is not valid: {e}"));
            match &rule.on {
                Match::ColumnEquals(c) => rules
                    .columns
                    .push((Column::Equals(c.trim().to_lowercase()), at)),
                Match::ColumnContains(c) => rules
                    .columns
                    .push((Column::Contains(c.trim().to_lowercase()), at)),
                Match::ColumnRegex(r) => rules.columns.push((Column::Regex(regex(r)?), at)),
                Match::ValueRegex(r) => rules.values.push((Value::Regex(regex(r)?), at)),
                Match::Preset(p) => rules
                    .values
                    .push((Value::Preset(*p, regex(p.regex())?), at)),
                Match::Comment(c) => rules.comments.push((c.trim().to_lowercase(), at)),
            }
            rules.actions.push(rule.action);
            rules.labels.push(rule.label());
        }
        Ok(rules)
    }

    pub(super) fn has_columns(&self) -> bool {
        !self.columns.is_empty()
    }

    pub(super) fn action(&self, rule: usize) -> Action {
        self.actions[rule]
    }

    pub(super) fn label(&self, rule: usize) -> &str {
        &self.labels[rule]
    }

    /// The first rule whose column match fits `name`.
    pub(super) fn column(&self, name: &str) -> Option<usize> {
        let lower = name.to_lowercase();
        self.columns
            .iter()
            .find(|(c, _)| match c {
                Column::Equals(t) => lower == *t,
                Column::Contains(t) => lower.contains(t.as_str()),
                Column::Regex(r) => r.is_match(name),
            })
            .map(|&(_, at)| at)
    }

    /// The first rule whose value match finds something in `value`.
    pub(super) fn value(&self, value: &str) -> Option<usize> {
        self.values
            .iter()
            .find(|(v, _)| match v {
                Value::Regex(r) => r.is_match(value),
                Value::Preset(p, r) => r.find_iter(value).any(|m| p.valid(m.as_str())),
            })
            .map(|&(_, at)| at)
    }

    /// The first comment rule whose text is in one of `comments`.
    pub(super) fn comment<'a>(
        &self,
        comments: impl Iterator<Item = &'a str> + Clone,
    ) -> Option<usize> {
        self.comments
            .iter()
            .find(|(text, _)| {
                comments
                    .clone()
                    .any(|c| c.to_lowercase().contains(text.as_str()))
            })
            .map(|&(_, at)| at)
    }

    /// What a value becomes under `action`.
    pub(super) fn apply(&self, action: Action, value: &str) -> String {
        match action {
            Action::Mask | Action::Drop => MASK.into(),
            Action::KeepLast4 => {
                let chars: Vec<char> = value.chars().collect();
                if chars.len() > 4 {
                    let last: String = chars[chars.len() - 4..].iter().collect();
                    format!("{MASK}{last}")
                } else {
                    MASK.into()
                }
            }
            Action::Hash => {
                let tag = ring::hmac::sign(&self.key, value.as_bytes());
                let hex: String = tag.as_ref()[..6]
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                format!("#{hex}")
            }
        }
    }
}
