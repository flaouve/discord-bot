use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use tokio::sync::Mutex as AsyncMutex;
use tracing::warn;

use super::client::DiscordError;

pub const DEFAULT_STEP_DELAY: Duration = Duration::from_millis(350);
pub const DEFAULT_MAX_RETRIES: usize = 4;
pub const DEFAULT_MAX_BACKOFF: Duration = Duration::from_secs(30);
const LOCK_MAP_PRUNE_THRESHOLD: usize = 1024;

#[derive(Debug, Default)]
pub struct ActiveOperationGuard {
    active_restores: StdMutex<HashSet<String>>,
}

pub type OperationSuppression = ActiveOperationGuard;

impl ActiveOperationGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn try_acquire_restore(self: &Arc<Self>, guild_id: &str) -> Option<SuppressionGuard> {
        if guild_id.is_empty() {
            return None;
        }
        let mut guard = self
            .active_restores
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if guard.contains(guild_id) {
            return None;
        }
        guard.insert(guild_id.to_string());
        Some(SuppressionGuard {
            registry: Arc::clone(self),
            guild_id: guild_id.to_string(),
        })
    }

    pub fn is_suppressed(&self, guild_id: &str) -> bool {
        if guild_id.is_empty() {
            return false;
        }
        let guard = self
            .active_restores
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.contains(guild_id)
    }
}

#[derive(Debug)]
pub struct SuppressionGuard {
    registry: Arc<ActiveOperationGuard>,
    guild_id: String,
}

impl Drop for SuppressionGuard {
    fn drop(&mut self) {
        let mut guard = self
            .registry
            .active_restores
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.remove(&self.guild_id);
    }
}

#[derive(Debug)]
pub struct ApiQueue {
    guild_locks: StdMutex<HashMap<String, Arc<AsyncMutex<()>>>>,
    step_delay: Duration,
    max_retries: usize,
    max_backoff: Duration,
}

impl Default for ApiQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl ApiQueue {
    pub fn new() -> Self {
        Self::with_runtime_config(DEFAULT_STEP_DELAY, DEFAULT_MAX_RETRIES, DEFAULT_MAX_BACKOFF)
    }

    pub fn for_tests() -> Self {
        Self::with_runtime_config(Duration::ZERO, DEFAULT_MAX_RETRIES, DEFAULT_MAX_BACKOFF)
    }

    pub fn with_config(step_delay: Duration, max_retries: usize) -> Self {
        Self::with_runtime_config(step_delay, max_retries, DEFAULT_MAX_BACKOFF)
    }

    pub fn with_runtime_config(
        step_delay: Duration,
        max_retries: usize,
        max_backoff: Duration,
    ) -> Self {
        Self {
            guild_locks: StdMutex::new(HashMap::new()),
            step_delay,
            max_retries,
            max_backoff,
        }
    }

    pub fn step_delay(&self) -> Duration {
        self.step_delay
    }

    pub fn max_retries(&self) -> usize {
        self.max_retries
    }

    pub fn max_backoff(&self) -> Duration {
        self.max_backoff
    }

    fn guild_mutex(&self, guild_id: &str) -> Arc<AsyncMutex<()>> {
        let key = if guild_id.is_empty() {
            "__global__"
        } else {
            guild_id
        };
        let mut guard = self.guild_locks.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() > LOCK_MAP_PRUNE_THRESHOLD {
            guard.retain(|_, lock| Arc::strong_count(lock) > 1);
        }
        Arc::clone(
            guard
                .entry(key.to_string())
                .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
        )
    }

    pub async fn run<F, Fut, T>(&self, guild_id: &str, mut op: F) -> Result<T, DiscordError>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<T, DiscordError>>,
    {
        let lock = self.guild_mutex(guild_id);
        let _permit = lock.lock().await;

        let mut attempt = 0usize;
        loop {
            match op().await {
                Ok(val) => {
                    if !self.step_delay.is_zero() {
                        tokio::time::sleep(self.step_delay).await;
                    }
                    return Ok(val);
                }
                Err(err) => {
                    if let Some(retry_after) = err.rate_limit_retry_after() {
                        if attempt < self.max_retries {
                            let mult = 1u32.checked_shl(attempt as u32).unwrap_or(u32::MAX);
                            let base = if retry_after.is_zero() && !self.step_delay.is_zero() {
                                Duration::from_millis(250)
                            } else {
                                retry_after
                            };
                            let wait = base.saturating_mul(mult).min(self.max_backoff);
                            warn!(
                                guild_id,
                                attempt,
                                wait_ms = wait.as_millis() as u64,
                                "discord rate limited; retrying queued api operation"
                            );
                            if !wait.is_zero() {
                                tokio::time::sleep(wait).await;
                            } else {
                                tokio::task::yield_now().await;
                            }
                            attempt += 1;
                            continue;
                        }
                    }
                    return Err(err);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use super::*;

    #[test]
    fn active_operation_guard_releases_on_drop_and_panic() {
        let guard_reg = Arc::new(ActiveOperationGuard::new());
        assert!(!guard_reg.is_suppressed("g1"));

        let token = guard_reg.try_acquire_restore("g1").expect("acquire g1");
        assert!(guard_reg.is_suppressed("g1"));
        assert!(guard_reg.try_acquire_restore("g1").is_none());
        drop(token);
        assert!(!guard_reg.is_suppressed("g1"));

        let reg_clone = Arc::clone(&guard_reg);
        let res = std::panic::catch_unwind(move || {
            let _token = reg_clone.try_acquire_restore("g1").expect("re-acquire g1");
            assert!(reg_clone.is_suppressed("g1"));
            panic!("simulated failure");
        });
        assert!(res.is_err());
        assert!(!guard_reg.is_suppressed("g1"));
        assert!(guard_reg.try_acquire_restore("g1").is_some());
    }

    #[tokio::test]
    async fn api_queue_serializes_per_guild_and_retries_rate_limits() {
        let queue = Arc::new(ApiQueue::for_tests());
        let order = Arc::new(Mutex::new(Vec::<usize>::new()));

        let mut handles = Vec::new();
        for idx in 0..5 {
            let q = Arc::clone(&queue);
            let ord = Arc::clone(&order);
            handles.push(tokio::spawn(async move {
                q.run("guild-1", || {
                    let ord = Arc::clone(&ord);
                    async move {
                        tokio::task::yield_now().await;
                        ord.lock().unwrap().push(idx);
                        Ok::<(), DiscordError>(())
                    }
                })
                .await
            }));
        }
        for h in handles {
            h.await.unwrap().unwrap();
        }
        assert_eq!(order.lock().unwrap().len(), 5);

        let attempts = Arc::new(AtomicUsize::new(0));
        let res = queue
            .run("guild-1", || {
                let attempts = Arc::clone(&attempts);
                async move {
                    let cur = attempts.fetch_add(1, Ordering::SeqCst);
                    if cur < 2 {
                        Err(DiscordError::RateLimited {
                            retry_after_ms: 0,
                            message: "429".to_string(),
                        })
                    } else {
                        Ok(42_u32)
                    }
                }
            })
            .await;
        assert_eq!(res, Ok(42));
        assert_eq!(attempts.load(Ordering::SeqCst), 3);
    }
}
