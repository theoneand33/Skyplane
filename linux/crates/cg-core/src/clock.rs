//! Time sources shared by frames, the engine and the store.

use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

/// Milliseconds on a clock that never goes backwards. Only differences are meaningful.
///
/// It is the clock of the timers, so a test that pauses them pauses this one as well.
pub fn monotonic_ms() -> f64 {
    static START: LazyLock<std::time::Instant> = LazyLock::new(std::time::Instant::now);
    // A clock that was paused before the first call is a little behind the start, and still has to be above 0.
    const AHEAD: Duration = Duration::from_secs(60);
    (Instant::now() + AHEAD).saturating_duration_since(Instant::from_std(*START)).as_secs_f64() * 1_000.0
}

/// Seconds since the Unix epoch.
pub fn unix_seconds() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}
