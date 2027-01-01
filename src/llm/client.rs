use std::time::{Duration, Instant};

use anyhow::{Result as AnyResult, bail, ensure};
use tokio::time::{sleep, timeout};
use tracing::warn;

use crate::report::RunMetrics;

use super::quota::{Quota, QuotaUpdate};

const MAX_WAIT: Duration = Duration::from_secs(60);
const RUN_LIMIT: Duration = Duration::from_mins(30);

#[derive(Clone, Copy, Debug)]
pub enum Stage {
    Triage,
    Extraction,
}

pub enum Failure {
    Credentials,
    Rejected(&'static str),
    Transient(&'static str),
    Size(&'static str),
    Malformed,
}

pub struct Attempt {
    pub result: Result<String, Failure>,
    pub usage: Option<(usize, usize)>,
    pub quota: QuotaUpdate,
}

impl Attempt {
    pub fn failed(reason: Failure) -> Self {
        Self {
            result: Err(reason),
            usage: None,
            quota: QuotaUpdate::default(),
        }
    }
}

struct Model<'a> {
    name: &'a str,
    quota: Quota,
}

pub struct Router<'a> {
    models: Vec<Model<'a>>,
    account: Quota,
    deadline: Instant,
    replay_time: Option<Instant>,
    disabled: bool,
}

impl<'a> Router<'a> {
    pub fn new(names: impl Iterator<Item = &'a str>, replay: bool) -> Self {
        let now = Instant::now();
        let mut models = Vec::<Model>::new();
        for name in names {
            if !models.iter().any(|m| m.name == name) {
                models.push(Model {
                    name,
                    quota: Quota::new(now),
                });
            }
        }
        Self {
            models,
            account: Quota::new(now),
            deadline: now + RUN_LIMIT,
            replay_time: replay.then_some(now),
            disabled: false,
        }
    }

    fn now(&self) -> Instant {
        self.replay_time.unwrap_or_else(Instant::now)
    }

    pub async fn run<T, Request>(
        &mut self,
        (stage, count): (Stage, usize),
        prepare: impl Fn(&str) -> (Request, u64),
        mut send: impl AsyncFnMut(&Request) -> Attempt,
        metrics: &mut RunMetrics,
        parse: impl Fn(&str) -> AnyResult<T>,
    ) -> AnyResult<Option<T>> {
        ensure!(!self.disabled, "provider credentials disabled");
        let mut pending: Vec<_> = self
            .models
            .iter()
            .enumerate()
            .filter_map(|(i, m)| {
                let (body, estimate) = prepare(m.name);
                m.quota.fits(estimate).then_some((i, body, estimate, false))
            })
            .collect();
        if pending.is_empty() && !self.models.is_empty() {
            return Ok(None);
        }
        let mut remaining = MAX_WAIT;
        while !pending.is_empty() {
            let now = self.now();
            let Some((pos, wait)) = pending
                .iter()
                .enumerate()
                .filter_map(|(pos, (i, _, need, _))| {
                    let model = self.models.get(*i)?;
                    Some((
                        pos,
                        model
                            .quota
                            .delay(now, *need)
                            .max(self.account.delay(now, *need)),
                    ))
                })
                .min_by_key(|(_, delay)| *delay)
            else {
                break;
            };
            if wait > remaining || wait >= self.deadline.saturating_duration_since(now) {
                metrics.deferred_seconds =
                    Some(wait.as_secs() + u64::from(wait.subsec_nanos() != 0));
                bail!("quota or run deadline reached, next eligible in {wait:?}");
            }
            if !wait.is_zero() {
                remaining -= wait;
                metrics.wait_seconds += wait.as_secs_f64();
                if let Some(clock) = &mut self.replay_time {
                    *clock += wait;
                } else {
                    sleep(wait).await;
                }
                continue;
            }
            let (i, body, estimate, retry) = pending.remove(pos);
            let Some(model) = self.models.get_mut(i) else {
                break;
            };
            metrics.dispatch(stage, model.name, i != 0, retry, estimate);
            model.quota.reserve(now, estimate);
            self.account.reserve(now, estimate);
            let attempt = timeout(self.deadline - now, send(&body))
                .await
                .unwrap_or_else(|_| Attempt::failed(Failure::Transient("deadline")));
            let finished = self.replay_time.unwrap_or_else(Instant::now);
            metrics.elapsed_seconds += finished.duration_since(now).as_secs_f64();
            let actual = attempt.usage.map(|(input, output)| {
                metrics.input_tokens = metrics.input_tokens.saturating_add(input);
                metrics.output_tokens = metrics.output_tokens.saturating_add(output);
                input.saturating_add(output) as u64
            });
            model.quota.reconcile(estimate, actual);
            self.account.reconcile(estimate, actual);
            let backoff = matches!(attempt.result, Err(Failure::Transient(_))).then(|| {
                let jitter = if self.replay_time.is_some() {
                    0
                } else {
                    u64::from(jiff::Timestamp::now().subsec_nanosecond().unsigned_abs() % 500)
                };
                Duration::from_millis((if retry { 4000 } else { 2000 }) + jitter)
            });
            model.quota.observe(&attempt.quota, finished, backoff);
            let failure = match attempt
                .result
                .and_then(|text| parse(&text).map_err(|_| Failure::Malformed))
            {
                Ok(value) => return Ok(Some(value)),
                Err(failure) => failure,
            };
            let reason = metrics.record_failure(stage, model.name, &failure);
            if matches!(failure, Failure::Credentials) {
                self.disabled = true;
            }
            match failure {
                Failure::Credentials | Failure::Rejected(_) => bail!("{reason}"),
                Failure::Size(_) if count > 1 => return Ok(None),
                // A 429 can reveal a smaller window than the one we reserved against.
                // Never resubmit a request that cannot fit even after a reset.
                Failure::Transient(_) if !retry && model.quota.fits(estimate) => {
                    pending.push((i, body, estimate, true));
                }
                Failure::Malformed | Failure::Size(_) | Failure::Transient(_) => {}
            }
        }
        bail!("no usable inference response")
    }
}

impl RunMetrics {
    fn dispatch(&mut self, stage: Stage, name: &str, fallback: bool, retry: bool, estimate: u64) {
        self.retries += usize::from(retry);
        self.fallbacks += usize::from(fallback && !retry);
        self.attempts += 1;
        *self.attempts_by_model.entry(name.to_owned()).or_default() += 1;
        match stage {
            Stage::Triage => self.triage_calls += 1,
            Stage::Extraction => self.extraction_calls += 1,
        }
        self.estimated_tokens += estimate;
    }

    fn record_failure(&mut self, stage: Stage, name: &str, failure: &Failure) -> &'static str {
        let reason = match failure {
            Failure::Credentials => "credentials rejected",
            Failure::Size(reason) | Failure::Transient(reason) | Failure::Rejected(reason) => {
                reason
            }
            Failure::Malformed => {
                self.invalid_responses += 1;
                "invalid response"
            }
        };
        *self.failures.entry(reason.to_owned()).or_default() += 1;
        warn!(model = name, ?stage, reason, "inference failed");
        reason
    }
}
