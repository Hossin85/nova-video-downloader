//! Shared token-bucket rate limiter used by the native download engine.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Limiter shared by all connections of one download. `rate_bps == 0`
/// means unlimited.
pub struct RateLimiter {
    rate_bps: AtomicU64,
    unlimited: AtomicBool,
    state: Mutex<(Instant, f64)>,
}

impl RateLimiter {
    /// New limiter; `rate_bps == 0` disables limiting.
    pub fn new(rate_bps: u64) -> Self {
        Self {
            rate_bps: AtomicU64::new(rate_bps),
            unlimited: AtomicBool::new(rate_bps == 0),
            state: Mutex::new((Instant::now(), 0.0)),
        }
    }

    pub fn set_rate(&self, rate_bps: u64) {
        self.rate_bps.store(rate_bps, Ordering::Relaxed);
        self.unlimited.store(rate_bps == 0, Ordering::Relaxed);
        *self.state.lock().unwrap() = (Instant::now(), 0.0);
    }

    /// Consume `want` bytes of bandwidth, sleeping when the bucket is empty.
    /// Requests larger than the burst cap (1 second of bandwidth) are granted
    /// in successive slices — total wait ≈ want / rate.
    pub async fn acquire(&self, want: u64) {
        if want == 0 {
            return;
        }
        let mut remaining = want as f64;
        loop {
            if self.unlimited.load(Ordering::Relaxed) {
                return;
            }
            let rate = self.rate_bps.load(Ordering::Relaxed);
            if rate == 0 {
                return;
            }
            let wait_secs = {
                let mut st = self.state.lock().unwrap();
                let now = Instant::now();
                let elapsed = now.duration_since(st.0).as_secs_f64();
                st.0 = now;
                // Refill the bucket, capping the burst at 1 second of traffic.
                st.1 = (st.1 + elapsed * rate as f64).min(rate as f64);
                let grant = remaining.min(st.1);
                if grant > 0.0 {
                    st.1 -= grant;
                    remaining -= grant;
                }
                if remaining <= 0.0 {
                    return;
                }
                Some((remaining / rate as f64).max(0.01))
            };
            if let Some(secs) = wait_secs {
                tokio::time::sleep(Duration::from_secs_f64(secs.min(1.0))).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[tokio::test]
    async fn unlimited_is_immediate() {
        let lim = RateLimiter::new(0);
        let start = Instant::now();
        lim.acquire(10_000_000).await;
        assert!(start.elapsed() < Duration::from_millis(50));
    }

    #[tokio::test]
    async fn limited_sleeps() {
        // 100 KB/s, asking for 200 KB must take ~1 second.
        let lim = RateLimiter::new(100_000);
        let start = Instant::now();
        lim.acquire(200_000).await;
        let elapsed = start.elapsed();
        assert!(
            elapsed >= Duration::from_millis(700),
            "expected >= 0.7s, got {elapsed:?}"
        );
        assert!(elapsed < Duration::from_secs(4), "got {elapsed:?}");
    }
}
