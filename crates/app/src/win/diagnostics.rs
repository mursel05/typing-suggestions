use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const SLOW_CALLBACK_US: u64 = 1_000;
const LATE_DELIVERY_MS: u64 = 50;
const SLOW_STEP: Duration = Duration::from_millis(25);

struct HookStats {
    callbacks: AtomicU64,
    slow_callbacks: AtomicU64,
    max_callback_us: AtomicU64,
    late_deliveries: AtomicU64,
    max_delivery_ms: AtomicU64,
}

static HOOK_STATS: HookStats = HookStats {
    callbacks: AtomicU64::new(0),
    slow_callbacks: AtomicU64::new(0),
    max_callback_us: AtomicU64::new(0),
    late_deliveries: AtomicU64::new(0),
    max_delivery_ms: AtomicU64::new(0),
};

#[derive(Clone, Copy)]
pub enum Outcome {
    Shown,
    NoPrediction,
    NoCaret,
}

static SHOWN: AtomicU64 = AtomicU64::new(0);
static NO_PREDICTION: AtomicU64 = AtomicU64::new(0);
static NO_CARET: AtomicU64 = AtomicU64::new(0);

pub fn record_outcome(outcome: Outcome) {
    let counter = match outcome {
        Outcome::Shown => &SHOWN,
        Outcome::NoPrediction => &NO_PREDICTION,
        Outcome::NoCaret => &NO_CARET,
    };
    counter.fetch_add(1, Ordering::Relaxed);
}

fn log_outcome_report() {
    let shown = SHOWN.swap(0, Ordering::Relaxed);
    let no_prediction = NO_PREDICTION.swap(0, Ordering::Relaxed);
    let no_caret = NO_CARET.swap(0, Ordering::Relaxed);
    if shown + no_prediction + no_caret > 0 {
        log::info!(
            "suggestions: {shown} shown, {no_prediction} with no confident prediction, {no_caret} with no caret position"
        );
    }
}

pub fn record_hook(callback: Duration, delivery_ms: u64) {
    let callback_us = u64::try_from(callback.as_micros()).unwrap_or(u64::MAX);
    let stats = &HOOK_STATS;
    stats.callbacks.fetch_add(1, Ordering::Relaxed);
    stats
        .max_callback_us
        .fetch_max(callback_us, Ordering::Relaxed);
    stats
        .max_delivery_ms
        .fetch_max(delivery_ms, Ordering::Relaxed);
    if callback_us >= SLOW_CALLBACK_US {
        stats.slow_callbacks.fetch_add(1, Ordering::Relaxed);
    }
    if delivery_ms >= LATE_DELIVERY_MS {
        stats.late_deliveries.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn log_hook_report() {
    log_outcome_report();
    let stats = &HOOK_STATS;
    let callbacks = stats.callbacks.swap(0, Ordering::Relaxed);
    if callbacks == 0 {
        return;
    }
    let slow = stats.slow_callbacks.swap(0, Ordering::Relaxed);
    let late = stats.late_deliveries.swap(0, Ordering::Relaxed);
    let max_callback_us = stats.max_callback_us.swap(0, Ordering::Relaxed);
    let max_delivery_ms = stats.max_delivery_ms.swap(0, Ordering::Relaxed);
    let report = format!(
        "keyboard hook: {callbacks} keys, max callback {max_callback_us} us ({slow} over {SLOW_CALLBACK_US} us), max delivery delay {max_delivery_ms} ms ({late} over {LATE_DELIVERY_MS} ms)"
    );
    if slow > 0 || late > 0 {
        log::warn!("{report}");
    } else {
        log::info!("{report}");
    }
}

pub fn timed<R>(step: &str, f: impl FnOnce() -> R) -> R {
    let started = Instant::now();
    let result = f();
    let elapsed = started.elapsed();
    if elapsed >= SLOW_STEP {
        log::warn!("slow {step}: {} ms", elapsed.as_millis());
    }
    result
}
