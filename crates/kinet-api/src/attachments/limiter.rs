//! Per-user, per-tenant, per-session, and server-wide attachment upload concurrency limiter.
//!
//! Ensures that one user or one tenant cannot monopolize the server-wide attachment upload
//! semaphore, and that duplicate parallel part uploads for the same multipart session are
//! rejected immediately before buffering any request body bytes.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use uuid::Uuid;

use crate::config::Config;
use crate::error::ApiError;

#[derive(Default)]
struct SlotTracker {
    tenant_counts: HashMap<Uuid, usize>,
    user_counts: HashMap<Uuid, usize>,
    active_sessions: HashSet<Uuid>,
}

/// RAII guard that releases per-tenant, per-user, and optional per-session upload slots on drop.
struct ScopedSlotGuard {
    tracker: Arc<Mutex<SlotTracker>>,
    tenant_id: Uuid,
    user_id: Uuid,
    session_id: Option<Uuid>,
}

impl Drop for ScopedSlotGuard {
    fn drop(&mut self) {
        let mut guard = self
            .tracker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        decrement_entry(&mut guard.tenant_counts, self.tenant_id);
        decrement_entry(&mut guard.user_counts, self.user_id);
        if let Some(session_id) = self.session_id {
            guard.active_sessions.remove(&session_id);
        }
    }
}

fn decrement_entry(map: &mut HashMap<Uuid, usize>, key: Uuid) {
    if let Some(count) = map.get_mut(&key) {
        if *count <= 1 {
            map.remove(&key);
        } else {
            *count -= 1;
        }
    }
}

/// Held concurrency permit covering per-session, per-user, per-tenant, and global upload slots.
///
/// Dropping this value releases every acquired slot immediately (including on early return,
/// request cancellation, or panic unwind).
pub struct UploadPermit {
    _global: OwnedSemaphorePermit,
    _scoped: ScopedSlotGuard,
}

/// Bounded concurrency limiter for attachment uploads across global, tenant, user, and session scopes.
pub struct UploadConcurrencyLimiter {
    global: Arc<Semaphore>,
    max_per_tenant: usize,
    max_per_user: usize,
    tracker: Arc<Mutex<SlotTracker>>,
}

impl UploadConcurrencyLimiter {
    /// Construct a limiter with explicit global, per-tenant, and per-user concurrency caps.
    pub fn new(global_max: usize, max_per_tenant: usize, max_per_user: usize) -> Self {
        Self {
            global: Arc::new(Semaphore::new(global_max.max(1))),
            max_per_tenant: max_per_tenant.max(1),
            max_per_user: max_per_user.max(1),
            tracker: Arc::new(Mutex::new(SlotTracker::default())),
        }
    }

    /// Construct a limiter from the running server [`Config`].
    pub fn from_config(config: &Config) -> Self {
        Self::new(
            config.attachment_upload_concurrency,
            config.attachment_upload_per_tenant_concurrency,
            config.attachment_upload_per_user_concurrency,
        )
    }

    /// Acquire scoped (session/user/tenant) and global upload permits.
    ///
    /// Per-session, per-user, and per-tenant caps are checked immediately before waiting on the
    /// global semaphore so a single noisy caller fails fast instead of queuing behind global
    /// capacity.
    pub async fn acquire(
        &self,
        tenant_id: Uuid,
        user_id: Uuid,
        session_id: Option<Uuid>,
        wait_timeout: Duration,
    ) -> Result<UploadPermit, ApiError> {
        let scoped = {
            let mut guard = self
                .tracker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(id) = session_id {
                if guard.active_sessions.contains(&id) {
                    // Retryable, unlike a 409: after a network drop the interrupted request keeps
                    // the session busy until its idle timeout, while the client already retries.
                    return Err(ApiError::TooManyRequests(
                        "another part upload is already in progress for this session; please retry"
                            .to_string(),
                    ));
                }
            }
            let user_active = guard.user_counts.get(&user_id).copied().unwrap_or(0);
            if user_active >= self.max_per_user {
                return Err(ApiError::TooManyRequests(
                    "too many concurrent attachment uploads for this user; please retry"
                        .to_string(),
                ));
            }
            let tenant_active = guard.tenant_counts.get(&tenant_id).copied().unwrap_or(0);
            if tenant_active >= self.max_per_tenant {
                return Err(ApiError::TooManyRequests(
                    "too many concurrent attachment uploads for this tenant; please retry"
                        .to_string(),
                ));
            }

            *guard.user_counts.entry(user_id).or_insert(0) += 1;
            *guard.tenant_counts.entry(tenant_id).or_insert(0) += 1;
            if let Some(id) = session_id {
                guard.active_sessions.insert(id);
            }

            ScopedSlotGuard {
                tracker: Arc::clone(&self.tracker),
                tenant_id,
                user_id,
                session_id,
            }
        };

        let global = tokio::time::timeout(wait_timeout, Arc::clone(&self.global).acquire_owned())
            .await
            .map_err(|_| {
                ApiError::ServiceUnavailable(
                    "upload capacity temporarily exhausted; please retry".to_string(),
                )
            })?
            .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))?;

        Ok(UploadPermit {
            _global: global,
            _scoped: scoped,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn enforces_per_user_per_tenant_session_and_global_limits() {
        let limiter = UploadConcurrencyLimiter::new(3, 2, 1);
        let tenant_a = Uuid::now_v7();
        let tenant_b = Uuid::now_v7();
        let user_a1 = Uuid::now_v7();
        let user_a2 = Uuid::now_v7();
        let user_a3 = Uuid::now_v7();
        let user_b1 = Uuid::now_v7();
        let session_1 = Uuid::now_v7();
        let wait = Duration::from_millis(20);

        let p1 = limiter
            .acquire(tenant_a, user_a1, Some(session_1), wait)
            .await
            .expect("first permit");

        // Duplicate parallel part upload for the same session -> retryable 429, because the holder may be a
        // dropped connection the server has not timed out yet.
        let dup_err = limiter
            .acquire(tenant_a, user_a1, Some(session_1), wait)
            .await
            .err()
            .expect("duplicate session must fail");
        assert!(matches!(dup_err, ApiError::TooManyRequests(_)));

        // Same user with another upload -> 429 Too Many Requests (per-user max 1).
        let user_err = limiter
            .acquire(tenant_a, user_a1, None, wait)
            .await
            .err()
            .expect("per-user limit must fail");
        assert!(matches!(user_err, ApiError::TooManyRequests(_)));

        // Second user in tenant A succeeds (tenant A now holds 2 of 2).
        let p2 = limiter
            .acquire(tenant_a, user_a2, None, wait)
            .await
            .expect("second tenant A user permit");

        // Third user in tenant A fails immediately with 429 (per-tenant max 2).
        let tenant_err = limiter
            .acquire(tenant_a, user_a3, None, wait)
            .await
            .err()
            .expect("per-tenant limit must fail");
        assert!(matches!(tenant_err, ApiError::TooManyRequests(_)));

        // Tenant B can still acquire the 3rd global permit (no cross-tenant starvation).
        let p3 = limiter
            .acquire(tenant_b, user_b1, None, wait)
            .await
            .expect("tenant B permit");

        // Global capacity is now 3/3, so another tenant times out with 503 and releases its scoped slot.
        let tenant_c = Uuid::now_v7();
        let user_c1 = Uuid::now_v7();
        let global_err = limiter
            .acquire(tenant_c, user_c1, None, wait)
            .await
            .err()
            .expect("global limit must time out");
        assert!(matches!(global_err, ApiError::ServiceUnavailable(_)));

        // Verify tenant C's scoped slot was cleaned up after global timeout.
        {
            let guard = limiter.tracker.lock().unwrap();
            assert!(!guard.tenant_counts.contains_key(&tenant_c));
            assert!(!guard.user_counts.contains_key(&user_c1));
        }

        drop(p1);
        drop(p2);
        drop(p3);

        // After dropping all permits, all internal maps are empty and session can be re-acquired.
        {
            let guard = limiter.tracker.lock().unwrap();
            assert!(guard.tenant_counts.is_empty());
            assert!(guard.user_counts.is_empty());
            assert!(guard.active_sessions.is_empty());
        }
        let _reacquired = limiter
            .acquire(tenant_a, user_a1, Some(session_1), wait)
            .await
            .expect("permit should be acquirable after release");
    }
}
