//! Runs one replay at a time in the background, so a front end can start it, poll it and stop it.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use querytap_explain::replay::{
    Pace, Progress, Report, Settings, SkipReason, Statement, replay, skip_reason,
};
use querytap_store::{QueryFilter, QueryRecord};
use serde::{Deserialize, Serialize};

use crate::Core;

/// The most statements one replay takes. A larger selection replays its latest ones.
pub const REPLAY_LIMIT: usize = 50_000;
/// How often a running replay reports its progress.
const PROGRESS_EVERY: Duration = Duration::from_millis(500);

/// What to replay and where. The password comes apart from it, for this run only.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayRequest {
    pub listener: u64,
    pub connection: Option<u64>,
    pub since_ms: Option<u64>,
    pub until_ms: Option<u64>,
    /// Only statements whose text contains this, like the query log's search.
    pub text: Option<String>,
    pub fingerprint: Option<String>,
    pub tag: Option<String>,
    /// The listener whose upstream gets the statements. Default: the captured listener's.
    pub target: Option<u64>,
    pub user: String,
    pub database: String,
    #[serde(default)]
    pub pace: Pace,
    /// The person marked the target as disposable for this run: writes run too.
    #[serde(default)]
    pub disposable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayStatus {
    pub running: bool,
    pub done: usize,
    pub total: usize,
    /// More statements matched than one replay takes.
    pub truncated: bool,
    pub report: Option<Report>,
    pub error: Option<String>,
    /// Who started the run, on a server.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_by: Option<String>,
    /// The target listener's name and upstream.
    pub target: String,
    pub started_at_ms: u64,
    /// The listener the statements were captured on, and the one they were sent to.
    pub listener: u64,
    pub target_listener: u64,
}

/// What a request selects, before it runs.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayPreview {
    pub statements: usize,
    pub connections: usize,
    pub truncated: bool,
    /// Statements that would be skipped, by reason, with the target as the request marks it.
    pub masked: usize,
    pub no_parameters: usize,
    pub writes: usize,
    pub copy: usize,
}

struct Run {
    progress: Arc<Progress>,
    truncated: bool,
    outcome: Mutex<Option<Result<Report, String>>>,
    started_by: Option<String>,
    target: String,
    started_at_ms: u64,
    listener: u64,
    target_listener: u64,
}

impl Run {
    fn finished(&self) -> bool {
        self.outcome
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    fn status(&self) -> ReplayStatus {
        let outcome = self
            .outcome
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let (report, error) = match outcome {
            None => (None, None),
            Some(Ok(report)) => (Some(report), None),
            Some(Err(e)) => (None, Some(e)),
        };
        ReplayStatus {
            running: report.is_none() && error.is_none(),
            done: self.progress.done.load(Ordering::Relaxed),
            total: self.progress.total.load(Ordering::Relaxed),
            truncated: self.truncated,
            report,
            error,
            started_by: self.started_by.clone(),
            target: self.target.clone(),
            started_at_ms: self.started_at_ms,
            listener: self.listener,
            target_listener: self.target_listener,
        }
    }
}

#[derive(Default)]
pub struct Replays {
    run: Mutex<Option<Arc<Run>>>,
}

fn statement(q: QueryRecord) -> Statement {
    Statement {
        connection: q.connection,
        started_at_ms: q.started_at_ms,
        duration_us: q.duration_us,
        sql: q.sql.to_string(),
        params: q.params,
        param_names: q.param_names,
        rows: q.rows,
        failed: q.error.is_some(),
        fingerprint: q.fingerprint,
    }
}

impl Core {
    /// The captured statements a request selects, oldest first, and whether there were more.
    pub fn replay_source(&self, request: &ReplayRequest) -> Result<(Vec<Statement>, bool), String> {
        let filter = QueryFilter {
            listener: Some(request.listener),
            connection: request.connection,
            since_ms: request.since_ms,
            until_ms: request.until_ms,
            text: request.text.clone(),
            fingerprint: request.fingerprint.clone(),
            tag: request.tag.clone(),
            limit: REPLAY_LIMIT + 1,
            ..QueryFilter::default()
        };
        let mut records = self.store().queries(&filter).map_err(|e| e.to_string())?;
        let truncated = records.len() > REPLAY_LIMIT;
        records.truncate(REPLAY_LIMIT);
        records.reverse();
        Ok((records.into_iter().map(statement).collect(), truncated))
    }

    pub fn replay_preview(&self, request: &ReplayRequest) -> Result<ReplayPreview, String> {
        let engine = self
            .defs()
            .into_iter()
            .find(|d| d.id == request.listener)
            .ok_or("This listener no longer exists.")?
            .engine;
        let (statements, truncated) = self.replay_source(request)?;
        let mut preview = ReplayPreview {
            statements: statements.len(),
            connections: statements
                .iter()
                .map(|s| s.connection)
                .collect::<std::collections::HashSet<_>>()
                .len(),
            truncated,
            ..ReplayPreview::default()
        };
        for s in &statements {
            match skip_reason(engine, s, request.disposable) {
                Some(SkipReason::Masked) => preview.masked += 1,
                Some(SkipReason::NoParameters) => preview.no_parameters += 1,
                Some(SkipReason::Writes) => preview.writes += 1,
                Some(SkipReason::Copy) => preview.copy += 1,
                None => {}
            }
        }
        Ok(preview)
    }

    /// Starts a replay in the background. Fails when one is already running or nothing matches.
    /// `password` logs in to the target for this run only and is never stored. `started_by`
    /// names the person on a server. Progress and the result go to [`crate::Notify::replay`].
    pub fn replay_start(
        &self,
        request: ReplayRequest,
        password: String,
        started_by: Option<String>,
    ) -> Result<(), String> {
        let mut slot = self.replays.run.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_some_and(|r| !r.finished()) {
            return Err("A replay is already running. Stop it or wait for it to finish.".into());
        }
        let defs = self.defs();
        let source = defs
            .iter()
            .find(|d| d.id == request.listener)
            .ok_or("This listener no longer exists.")?;
        let def = defs
            .iter()
            .find(|d| d.id == request.target.unwrap_or(request.listener))
            .ok_or("The target listener no longer exists.")?
            .clone();
        if def.engine != source.engine {
            return Err("The target listener uses a different database engine.".into());
        }
        let (statements, truncated) = self.replay_source(&request)?;
        if statements.is_empty() {
            return Err(
                "No captured statements match. Pick another connection or time range.".into(),
            );
        }
        let engine = def.engine;
        let (listener, target_listener) = (request.listener, def.id);
        let name = format!("{} ({}:{})", def.name, def.upstream_host, def.upstream_port);
        let target = crate::explain::target(def, request.user, request.database, password)?;
        let settings = Settings {
            pace: request.pace,
            disposable: request.disposable,
        };
        let progress = Arc::new(Progress::default());
        progress.total.store(statements.len(), Ordering::Relaxed);
        let run = Arc::new(Run {
            progress: progress.clone(),
            truncated,
            outcome: Mutex::new(None),
            started_by,
            target: name,
            started_at_ms: crate::now_ms(),
            listener,
            target_listener,
        });
        let notify = self.notify.clone();
        notify.replay(&run.status());
        let r = run.clone();
        self.runtime().spawn(async move {
            let work = replay(engine, target, statements, settings, progress);
            tokio::pin!(work);
            let mut tick = tokio::time::interval(PROGRESS_EVERY);
            tick.tick().await;
            let result = loop {
                tokio::select! {
                    result = &mut work => break result.map_err(|e| e.to_string()),
                    _ = tick.tick() => notify.replay(&r.status()),
                }
            };
            *r.outcome.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
            notify.replay(&r.status());
        });
        *slot = Some(run);
        Ok(())
    }

    pub fn replay_status(&self) -> ReplayStatus {
        let slot = self.replays.run.lock().unwrap_or_else(|e| e.into_inner());
        slot.as_ref().map(|r| r.status()).unwrap_or_default()
    }

    /// Drops a finished replay's report, which holds captured statements and errors. A
    /// replay that still runs keeps going.
    pub fn forget_finished_replay(&self) {
        let mut slot = self.replays.run.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_some_and(|r| r.finished()) {
            *slot = None;
        }
    }

    /// Stops the running replay after the statements in flight. Its report covers what ran.
    pub fn replay_cancel(&self) {
        if let Some(run) = self
            .replays
            .run
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            run.progress.cancel.store(true, Ordering::Relaxed);
        }
    }
}
