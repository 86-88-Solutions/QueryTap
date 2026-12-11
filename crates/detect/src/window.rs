use std::collections::VecDeque;

/// Event times inside a sliding window.
#[derive(Debug, Default)]
pub(crate) struct Window(VecDeque<u64>);

impl Window {
    /// Records an event. Returns how many events the window holds once it reaches `count`, and
    /// starts over so the next report needs another `count` events.
    pub fn hit(&mut self, at_ms: u64, window_ms: u64, count: usize) -> Option<usize> {
        while self
            .0
            .front()
            .is_some_and(|t| at_ms.saturating_sub(*t) > window_ms)
        {
            self.0.pop_front();
        }
        self.0.push_back(at_ms);
        let n = self.0.len();
        (n >= count.max(1)).then(|| {
            self.0.clear();
            n
        })
    }
}
