use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A token bucket per caller. `burst` requests may arrive at once; after that, one request is
/// allowed every `interval`.
pub struct RateLimiter {
    interval: Duration,
    burst: f64,
    buckets: Mutex<HashMap<String, (f64, Instant)>>,
}

impl RateLimiter {
    pub fn new(per_minute: u32, burst: u32) -> Self {
        Self {
            interval: Duration::from_secs_f64(60.0 / f64::from(per_minute.max(1))),
            burst: f64::from(burst.max(1)),
            buckets: Mutex::default(),
        }
    }

    /// `Ok(())` if the caller may proceed, or how long to wait before trying again.
    pub fn check(&self, caller: &str) -> Result<(), Duration> {
        self.check_at(caller, Instant::now())
    }

    pub(crate) fn check_at(&self, caller: &str, now: Instant) -> Result<(), Duration> {
        let mut buckets = self.buckets.lock().unwrap_or_else(|p| p.into_inner());
        let (tokens, last) = buckets
            .entry(caller.to_owned())
            .or_insert((self.burst, now));
        let refill =
            now.saturating_duration_since(*last).as_secs_f64() / self.interval.as_secs_f64();
        *tokens = (*tokens + refill).min(self.burst);
        *last = now;
        if *tokens >= 1.0 {
            *tokens -= 1.0;
            Ok(())
        } else {
            Err(self.interval.mul_f64(1.0 - *tokens))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burst_then_refill_per_caller() {
        let rl = RateLimiter::new(60, 3); // one token per second
        let t0 = Instant::now();
        for _ in 0..3 {
            assert!(rl.check_at("a", t0).is_ok());
        }
        let wait = rl.check_at("a", t0).unwrap_err();
        assert!(wait <= Duration::from_secs(1) && wait > Duration::ZERO);
        // Another caller is unaffected.
        assert!(rl.check_at("b", t0).is_ok());
        // Half a second later there is still not a whole token; a second later there is.
        assert!(rl.check_at("a", t0 + Duration::from_millis(500)).is_err());
        assert!(rl.check_at("a", t0 + Duration::from_millis(1100)).is_ok());
    }

    #[test]
    fn tokens_do_not_exceed_burst() {
        let rl = RateLimiter::new(60, 2);
        let t0 = Instant::now();
        assert!(rl.check_at("a", t0).is_ok());
        let later = t0 + Duration::from_secs(3600);
        assert!(rl.check_at("a", later).is_ok());
        assert!(rl.check_at("a", later).is_ok());
        assert!(rl.check_at("a", later).is_err());
    }
}
