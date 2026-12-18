//! The `querytap.toml` file a team commits to its repo. Names match the app's rule settings.

use std::fs;
use std::path::{Path, PathBuf};

use querytap_detect::{Rules, Tuning};
use serde::Deserialize;

/// Looked up in the working directory when `--config` is not given.
pub const DEFAULT_FILE: &str = "querytap.toml";

#[derive(Deserialize, Default, Debug)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Config {
    pub engine: Option<String>,
    pub listen: Option<String>,
    pub upstream: Option<String>,
    pub fail_on: Option<Vec<String>>,
    pub ignore: Option<Vec<String>>,
    pub format: Option<String>,
    pub output: Option<PathBuf>,
    pub query_log: Option<PathBuf>,
    pub query_log_format: Option<String>,
    pub tls: Option<String>,
    pub tls_ca: Option<PathBuf>,
    /// The test command, when it is not given after `--`.
    pub command: Option<Vec<String>>,
    /// How many query groups the report lists.
    pub top_groups: Option<usize>,
    pub rules: Rules,
    pub tuning: Tuning,
    pub baseline: BaselineLimits,
}

/// The `[baseline]` section: limits for `--baseline`. Percent values, and a floor in ms.
#[derive(Deserialize, Default, Debug)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct BaselineLimits {
    pub max_query_growth: Option<f64>,
    pub max_time_growth: Option<f64>,
    pub min_time_ms: Option<f64>,
    pub min_shape_calls: Option<u64>,
}

/// An explicit path must exist. Without one, `querytap.toml` is used when it is there.
pub fn load(path: Option<&Path>) -> Result<Config, String> {
    let path = match path {
        Some(p) => p,
        None if Path::new(DEFAULT_FILE).is_file() => Path::new(DEFAULT_FILE),
        None => return Ok(Config::default()),
    };
    let text =
        fs::read_to_string(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    toml::from_str(&text).map_err(|e| format!("Invalid config {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_section() {
        let c: Config = toml::from_str(
            r#"
            engine = "mysql"
            upstream = "db:5432"
            failOn = ["select_star"]
            queryLog = "q.csv"
            command = ["npm", "test"]
            topGroups = 5
            [rules]
            slowQueryMs = 500
            selectStar = false
            [baseline]
            maxQueryGrowth = 10
            minTimeMs = 25.5
            minShapeCalls = 3
            [tuning]
            muted = ["select 1"]
            [[tuning.exclusions]]
            rule = "select_star"
            table = "users"
            "#,
        )
        .unwrap();
        assert_eq!(c.engine.as_deref(), Some("mysql"));
        assert_eq!(c.upstream.as_deref(), Some("db:5432"));
        assert_eq!(c.query_log, Some(PathBuf::from("q.csv")));
        assert_eq!(c.rules.slow_query_ms, 500);
        assert!(!c.rules.select_star);
        assert!(c.rules.n_plus_one, "unset rules keep their default");
        assert_eq!(c.baseline.max_query_growth, Some(10.0));
        assert_eq!(c.baseline.min_time_ms, Some(25.5));
        assert_eq!(c.baseline.max_time_growth, None);
        assert_eq!(c.baseline.min_shape_calls, Some(3));
        assert_eq!(c.top_groups, Some(5));
        assert_eq!(c.tuning.muted, ["select 1"]);
        assert_eq!(c.tuning.exclusions.len(), 1);
    }

    #[test]
    fn unknown_key_is_an_error() {
        assert!(toml::from_str::<Config>("upstrem = \"x\"").is_err());
    }
}
