//! Frame timing / FPS tracking, ticked once per present by the overlay hook.

use std::collections::VecDeque;
use std::time::Instant;

/// Rolling frame-time tracker. Ticked once per present.
pub struct FpsTracker {
    last: Instant,
    started: bool,
    /// Recent frame times, in seconds (newest at the back).
    history: VecDeque<f32>,
    capacity: usize,
}

/// A snapshot of frame-timing stats for the UI.
#[derive(Clone, Default)]
pub struct FpsSnapshot {
    pub fps: f32,
    pub frame_ms: f32,
    pub min_ms: f32,
    pub max_ms: f32,
    /// 1% low frame time (99th-percentile slowest frame), in ms.
    pub low1_ms: f32,
    /// Recent frame times in ms, oldest first (for a plot).
    pub history_ms: Vec<f32>,
}

impl FpsTracker {
    pub fn new() -> Self {
        Self {
            last: Instant::now(),
            started: false,
            history: VecDeque::new(),
            capacity: 240,
        }
    }

    /// Record a present. Ignores the first tick and implausible gaps (pauses,
    /// alt-tabs) so the average stays meaningful.
    pub fn tick(&mut self) {
        let now = Instant::now();
        if self.started {
            let dt = (now - self.last).as_secs_f32();
            if dt > 0.0 && dt < 1.0 {
                self.history.push_back(dt);
                while self.history.len() > self.capacity {
                    self.history.pop_front();
                }
            }
        }
        self.started = true;
        self.last = now;
    }

    pub fn snapshot(&self) -> FpsSnapshot {
        if self.history.is_empty() {
            return FpsSnapshot::default();
        }
        let sum: f32 = self.history.iter().sum();
        let n = self.history.len() as f32;
        let avg = sum / n;
        let min = self.history.iter().cloned().fold(f32::INFINITY, f32::min);
        let max = self.history.iter().cloned().fold(0.0_f32, f32::max);

        // 1% low = the slowest ~1% of frames.
        let mut sorted: Vec<f32> = self.history.iter().cloned().collect();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let idx = ((sorted.len() as f32 * 0.99).floor() as usize).min(sorted.len() - 1);
        let low1 = sorted[idx];

        FpsSnapshot {
            fps: if avg > 0.0 { 1.0 / avg } else { 0.0 },
            frame_ms: avg * 1000.0,
            min_ms: min * 1000.0,
            max_ms: max * 1000.0,
            low1_ms: low1 * 1000.0,
            history_ms: self.history.iter().map(|s| s * 1000.0).collect(),
        }
    }
}
