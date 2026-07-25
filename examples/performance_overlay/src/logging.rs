//! Minimal logger for the layer.
//!
//! Writes to stderr (gated by `GAMEOVERLAY_LOG`) and keeps a bounded ring buffer
//! of recent messages that the in-overlay log console panel displays.

use log::{LevelFilter, Metadata, Record};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::io::Write;
use std::sync::Once;

const RING_CAPACITY: usize = 200;

static RING: Lazy<Mutex<VecDeque<String>>> =
    Lazy::new(|| Mutex::new(VecDeque::with_capacity(RING_CAPACITY)));

/// Snapshot the recent log lines (oldest first) for the log console panel.
pub fn recent_logs() -> Vec<String> {
    RING.lock().iter().cloned().collect()
}

struct RingLogger;

impl log::Log for RingLogger {
    fn enabled(&self, _: &Metadata) -> bool {
        true
    }

    fn log(&self, record: &Record) {
        let line = format!("{:<5} {}", record.level(), record.args());
        let _ = writeln!(std::io::stderr(), "[gameoverlay] {line}");
        let mut ring = RING.lock();
        if ring.len() == RING_CAPACITY {
            ring.pop_front();
        }
        ring.push_back(line);
    }

    fn flush(&self) {}
}

static LOGGER: RingLogger = RingLogger;
static INIT: Once = Once::new();

/// Initialise logging once. Safe to call from every entry point.
pub fn init() {
    INIT.call_once(|| {
        let level = match std::env::var("GAMEOVERLAY_LOG").ok().as_deref() {
            Some("trace") => LevelFilter::Trace,
            Some("debug") => LevelFilter::Debug,
            Some("off") => LevelFilter::Off,
            Some("warn") => LevelFilter::Warn,
            Some("error") => LevelFilter::Error,
            _ => LevelFilter::Info,
        };
        let _ = log::set_logger(&LOGGER);
        log::set_max_level(level);
    });
}
