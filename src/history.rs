// A fixed-size scrolling history of samples, used for the
// Performance page graphs. Capacity samples are kept; pushing past
// capacity drops the oldest sample.

use std::collections::VecDeque;

pub const CAPACITY: usize = 60;

#[derive(Default)]
pub struct History {
    data: VecDeque<f64>,
}

impl History {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, value: f64) {
        if self.data.len() >= CAPACITY {
            self.data.pop_front();
        }
        self.data.push_back(value);
    }

    pub fn count(&self) -> usize {
        self.data.len()
    }

    /// Samples oldest first.
    pub fn samples(&self) -> impl Iterator<Item = f64> + '_ {
        self.data.iter().copied()
    }

    /// Largest sample (at least 1.0), used as the full-scale value
    /// for the auto-scaled rate graphs.
    pub fn peak(&self) -> f64 {
        self.data.iter().copied().fold(1.0f64, f64::max)
    }
}

/// Several parallel histories with a shared time axis — one
/// series per CPU core for the Performance page's per-core graph.
/// The series count is fixed by the first push; a later push with
/// a different width is truncated/padded to match.
#[derive(Default)]
pub struct MultiHistory {
    series: Vec<VecDeque<f64>>,
}

impl MultiHistory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, values: &[f64]) {
        if self.series.is_empty() {
            self.series = values
                .iter()
                .map(|_| VecDeque::with_capacity(CAPACITY))
                .collect();
        }
        for (i, deque) in self.series.iter_mut().enumerate() {
            if deque.len() >= CAPACITY {
                deque.pop_front();
            }
            deque.push_back(values.get(i).copied().unwrap_or(0.0));
        }
    }

    pub fn series_count(&self) -> usize {
        self.series.len()
    }

    pub fn count(&self) -> usize {
        self.series.first().map(|d| d.len()).unwrap_or(0)
    }

    /// Samples of one series, oldest first.
    pub fn samples(&self, series: usize) -> Vec<f64> {
        self.series
            .get(series)
            .map(|d| d.iter().copied().collect())
            .unwrap_or_default()
    }
}
