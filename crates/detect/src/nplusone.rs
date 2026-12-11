use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};

const MAX_TRACKED: usize = 50_000;

/// A run of the same query shape on one connection, each start within the window of the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Burst {
    pub first_ms: u64,
    pub last_ms: u64,
    pub count: usize,
    pub total_us: u64,
    /// True on the query that made the run reach the threshold. Later queries only extend it.
    pub opened: bool,
}

impl Burst {
    pub fn detail(&self) -> String {
        format!(
            "Ran {} times in {} ms on this connection, {} ms in total. \
             One query with a join, an IN list or a batch load would do.",
            self.count,
            self.last_ms - self.first_ms,
            self.total_us / 1000
        )
    }
}

#[derive(Debug, Default)]
struct Track {
    /// Start and duration of the queries within the window.
    recent: VecDeque<(u64, u64)>,
    burst: Option<Burst>,
}

/// Follows repeated query shapes per connection and reports the bursts they form.
#[derive(Debug, Default)]
pub struct Bursts {
    tracks: HashMap<(u64, String), Track>,
}

impl Bursts {
    /// Records one query and returns the burst it belongs to, if it is part of one.
    pub fn record(
        &mut self,
        connection: u64,
        fingerprint: &str,
        started_ms: u64,
        duration_us: u64,
        threshold: usize,
        window_ms: u64,
    ) -> Option<Burst> {
        if self.tracks.len() >= MAX_TRACKED {
            self.tracks.clear();
        }
        let track = self
            .tracks
            .entry((connection, fingerprint.to_owned()))
            .or_default();
        track.recent.push_back((started_ms, duration_us));
        let since = started_ms.saturating_sub(window_ms);
        while track.recent.front().is_some_and(|&(t, _)| t < since) {
            track.recent.pop_front();
        }
        if track.recent.len() == 1 {
            track.burst = None;
        }
        match &mut track.burst {
            Some(b) => {
                b.count += 1;
                b.total_us += duration_us;
                b.last_ms = started_ms;
                b.opened = false;
            }
            None if track.recent.len() >= threshold.max(2) => {
                track.burst = Some(Burst {
                    first_ms: track.recent[0].0,
                    last_ms: started_ms,
                    count: track.recent.len(),
                    total_us: track.recent.iter().map(|&(_, d)| d).sum(),
                    opened: true,
                });
            }
            None => {}
        }
        track.burst
    }

    /// Drops the history of a closed connection.
    pub fn forget(&mut self, connection: u64) {
        self.tracks.retain(|(c, _), _| *c != connection);
    }
}

#[cfg(test)]
mod tests;
