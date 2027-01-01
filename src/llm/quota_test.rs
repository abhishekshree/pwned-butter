use std::time::{Duration, Instant};

use super::{Quota, QuotaUpdate, Window};

#[test]
fn request_window_reopens_at_its_exact_boundary() {
    let start = Instant::now();
    let mut window = Window::new(2, Duration::from_secs(60), start);
    window.reserve(start, 2);
    assert_eq!(
        window.delay(start + Duration::from_secs(59), 1),
        Duration::from_secs(1)
    );
    assert_eq!(
        window.delay(start + Duration::from_secs(60), 1),
        Duration::ZERO
    );
}

#[test]
fn budget_waits_for_a_daily_reset_when_capacity_is_exhausted() {
    let start = Instant::now();
    let mut window = Window::new(5, Duration::from_hours(24), start);
    window.reserve(start, 5);
    assert_eq!(
        window.delay(start + Duration::from_secs(7), 1),
        Duration::from_secs(86_393)
    );
}

#[test]
fn exhausted_token_window_and_request_minute_use_distinct_resets() {
    let now = Instant::now();
    let mut quota = Quota::new(now);
    quota.reserve(now, 7000);
    quota.reconcile(7000, Some(500));
    quota.observe(
        &QuotaUpdate {
            tokens_remaining: Some(7500),
            token_reset: Some(Duration::from_secs(8)),
            ..QuotaUpdate::default()
        },
        now,
        None,
    );
    assert_eq!(quota.delay(now, 7500), Duration::ZERO);
    assert_eq!(quota.delay(now, 7501), Duration::from_secs(8));
    for _ in 0..9 {
        quota.reserve(now, 1);
    }
    assert!(quota.delay(now, 1) > Duration::from_secs(59));
    assert_eq!(
        quota.delay(now + Duration::from_secs(60), 1),
        Duration::ZERO
    );
    assert!(!quota.fits(8001));
}
