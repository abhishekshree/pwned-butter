use std::time::{Duration, Instant};

const TPM: u64 = 8_000;

#[derive(Default)]
pub struct QuotaUpdate {
    pub token_limit: Option<u64>,
    pub tokens_remaining: Option<u64>,
    pub token_reset: Option<Duration>,
    pub requests_remaining: Option<u64>,
    pub request_reset: Option<Duration>,
    pub retry_after: Option<Duration>,
}

pub struct Quota {
    ready_at: Option<Instant>,
    request_minute: Window,
    request_day: Window,
    token_minute: Window,
    token_day: Window,
}

#[derive(Debug, Clone, Copy)]
struct Window {
    limit: u64,
    remaining: u64,
    period: Duration,
    reset_at: Instant,
}

impl Window {
    fn new(limit: u64, period: Duration, now: Instant) -> Self {
        Self {
            limit,
            remaining: limit,
            period,
            reset_at: now + period,
        }
    }

    fn refresh(&mut self, now: Instant) {
        if now >= self.reset_at {
            self.remaining = self.limit;
            self.reset_at = now + self.period;
        }
    }

    fn delay(&self, now: Instant, needed: u64) -> Duration {
        let remaining = if now >= self.reset_at {
            self.limit
        } else {
            self.remaining
        };
        if remaining >= needed {
            Duration::ZERO
        } else {
            self.reset_at.saturating_duration_since(now)
        }
    }

    fn reserve(&mut self, now: Instant, needed: u64) {
        self.refresh(now);
        self.remaining = self.remaining.saturating_sub(needed);
    }
}

impl Quota {
    pub fn new(now: Instant) -> Self {
        Self {
            ready_at: None,
            request_minute: Window::new(10, Duration::from_secs(60), now),
            request_day: Window::new(100, Duration::from_hours(24), now),
            token_minute: Window::new(TPM, Duration::from_secs(60), now),
            token_day: Window::new(200_000, Duration::from_hours(24), now),
        }
    }

    pub fn reconcile(&mut self, estimate: u64, actual: Option<u64>) {
        if let Some(used) = actual {
            for bucket in [&mut self.token_minute, &mut self.token_day] {
                bucket.remaining = bucket
                    .remaining
                    .saturating_add(estimate)
                    .min(bucket.limit)
                    .saturating_sub(used);
            }
        }
    }

    pub fn observe(&mut self, update: &QuotaUpdate, now: Instant, backoff: Option<Duration>) {
        if let Some(limit) = update.token_limit {
            self.token_minute.limit = limit.min(TPM);
            self.token_minute.remaining = self.token_minute.remaining.min(limit);
        }
        for (bucket, remaining, reset) in [
            (
                &mut self.token_minute,
                update.tokens_remaining,
                update.token_reset,
            ),
            (
                &mut self.request_day,
                update.requests_remaining,
                update.request_reset,
            ),
        ] {
            if let Some(left) = remaining {
                bucket.remaining = left.min(bucket.limit);
                if let Some(wait) = reset {
                    bucket.reset_at = now + wait.min(Duration::from_hours(48));
                }
            }
        }
        if let Some(wait) = backoff {
            self.ready_at = Some(
                now + update
                    .retry_after
                    .unwrap_or(wait)
                    .min(Duration::from_hours(48)),
            );
        }
    }

    pub const fn fits(&self, estimate: u64) -> bool {
        estimate <= self.token_minute.limit
    }

    pub fn delay(&self, now: Instant, estimated_tokens: u64) -> Duration {
        let cooldown = self
            .ready_at
            .map_or(Duration::ZERO, |at| at.saturating_duration_since(now));
        cooldown
            .max(self.request_minute.delay(now, 1))
            .max(self.request_day.delay(now, 1))
            .max(self.token_minute.delay(now, estimated_tokens))
            .max(self.token_day.delay(now, estimated_tokens))
    }

    pub fn reserve(&mut self, now: Instant, estimated_tokens: u64) {
        self.request_minute.reserve(now, 1);
        self.request_day.reserve(now, 1);
        self.token_minute.reserve(now, estimated_tokens);
        self.token_day.reserve(now, estimated_tokens);
    }
}

#[cfg(test)]
#[path = "quota_test.rs"]
mod tests;
