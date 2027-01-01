//! Per-user, per-tenant, per-session, and server-wide attachment upload concurrency limiter.
//!
//! Ensures that one user or one tenant cannot monopolize the server-wide attachment upload
//! semaphore, and that duplicate parallel part uploads for the same multipart session are
//! rejected immediately before buffering any request body bytes.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;
use uuid::Uuid;

use crate::config::Config;
use crate::error::ApiError;

#[derive(Default)]
struct SlotTracker {
    /// One FIFO semaphore per tenant with an active or waiting upload.
    tenants: HashMap<Uuid, Arc<Semaphore>>,
    /// One FIFO semaphore per user with an active or waiting upload.
    users: HashMap<Uuid, Arc<Semaphore>>,
    active_sessions: HashSet<Uuid>,
}

/// RAII guard that releases per-tenant, per-user, and optional per-session upload slots on drop.
struct ScopedSlotGuard {
    tracker: Arc<Mutex<SlotTracker>>,
    tenant_id: Uuid,
    user_id: Uuid,
    session_id: Option<Uuid>,
    user_permit: Option<OwnedSemaphorePermit>,
    tenant_permit: Option<OwnedSemaphorePermit>,
}

impl Drop for ScopedSlotGuard {
    fn drop(&mut self) {
        // Permits hold a reference to their semaphore, so release them before pruning.
        self.tenant_permit = None;
        self.user_permit = None;
        let mut guard = self
            .tracker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        remove_if_unused(&mut guard.tenants, self.tenant_id);
        remove_if_unused(&mut guard.users, self.user_id);
        if let Some(session_id) = self.session_id {
            guard.active_sessions.remove(&session_id);
        }
    }
}

/// Drop a semaphore that no permit or waiter refers to. References are only taken from the map
/// while the tracker is locked, so a count of one cannot grow concurrently.
fn remove_if_unused(map: &mut HashMap<Uuid, Arc<Semaphore>>, key: Uuid) {
    if map
        .get(&key)
        .is_some_and(|slots| Arc::strong_count(slots) == 1)
    {
        map.remove(&key);
    }
}

/// Held concurrency permit covering per-session, per-user, per-tenant, and global upload slots.
///
/// Dropping this value releases every acquired slot immediately (including on early return,
/// request cancellation, or panic unwind).
pub struct UploadPermit {
    global: Option<OwnedSemaphorePermit>,
    _scoped: ScopedSlotGuard,
}

impl UploadPermit {
    /// Give up the global slot, for when no more file data is held in memory, and keep the others.
    pub fn release_global(&mut self) {
        self.global = None;
    }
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
    /// A busy session is rejected immediately. User, tenant, and global slots are then awaited in
    /// that order, each first come first served, within one shared `wait_timeout`. The user cap
    /// comes first so that one user can never fill the tenant's queue.
    pub async fn acquire(
        &self,
        tenant_id: Uuid,
        user_id: Uuid,
        session_id: Option<Uuid>,
        wait_timeout: Duration,
    ) -> Result<UploadPermit, ApiError> {
        let deadline = Instant::now() + wait_timeout;
        // `scoped` comes first so that it is dropped last and can prune the semaphores.
        let (mut scoped, user_slots, tenant_slots) = {
            let mut guard = self
                .tracker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(id) = session_id {
                if !guard.active_sessions.insert(id) {
                    // Retryable, unlike a 409: after a network drop the interrupted request keeps
                    // the session busy until its idle timeout, while the client already retries.
                    return Err(ApiError::TooManyRequests(
                        "another part upload is already in progress for this session; please retry"
                            .to_string(),
                    ));
                }
            }
            let user_slots = guard
                .users
                .entry(user_id)
                .or_insert_with(|| Arc::new(Semaphore::new(self.max_per_user)));
            let user_slots = Arc::clone(user_slots);
            let tenant_slots = guard
                .tenants
                .entry(tenant_id)
                .or_insert_with(|| Arc::new(Semaphore::new(self.max_per_tenant)));
            let tenant_slots = Arc::clone(tenant_slots);
            let scoped = ScopedSlotGuard {
                tracker: Arc::clone(&self.tracker),
                tenant_id,
                user_id,
                session_id,
                user_permit: None,
                tenant_permit: None,
            };
            (scoped, user_slots, tenant_slots)
        };

        scoped.user_permit = Some(
            acquire_slot(user_slots, deadline, || {
                ApiError::TooManyRequests(
                    "too many concurrent attachment uploads for this user; please retry"
                        .to_string(),
                )
            })
            .await?,
        );
        scoped.tenant_permit = Some(
            acquire_slot(tenant_slots, deadline, || {
                ApiError::TooManyRequests(
                    "too many concurrent attachment uploads for this tenant; please retry"
                        .to_string(),
                )
            })
            .await?,
        );
        let mut permit = UploadPermit {
            global: None,
            _scoped: scoped,
        };
        self.renew_global(&mut permit, deadline).await?;
        Ok(permit)
    }

    /// Pass the global slot of `permit` on to the upload that has waited longest, if any, and wait
    /// until `deadline` for another one. The session, user and tenant slots are kept throughout.
    pub async fn renew_global(
        &self,
        permit: &mut UploadPermit,
        deadline: Instant,
    ) -> Result<(), ApiError> {
        permit.release_global();
        let global = acquire_slot(Arc::clone(&self.global), deadline, || {
            ApiError::ServiceUnavailable(
                "upload capacity temporarily exhausted; please retry".to_string(),
            )
        })
        .await?;
        permit.global = Some(global);
        Ok(())
    }
}

/// Wait for a slot until `deadline`, failing with `on_timeout` when none is released in time.
async fn acquire_slot(
    slots: Arc<Semaphore>,
    deadline: Instant,
    on_timeout: impl FnOnce() -> ApiError,
) -> Result<OwnedSemaphorePermit, ApiError> {
    tokio::time::timeout_at(deadline, slots.acquire_owned())
        .await
        .map_err(|_| on_timeout())?
        .map_err(|err| ApiError::Internal(anyhow::Error::new(err)))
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

        // Third user in tenant A times out with 429 (per-tenant max 2).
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
            assert!(!guard.tenants.contains_key(&tenant_c));
            assert!(!guard.users.contains_key(&user_c1));
        }

        drop(p1);
        drop(p2);
        drop(p3);

        // After dropping all permits, all internal maps are empty and session can be re-acquired.
        {
            let guard = limiter.tracker.lock().unwrap();
            assert!(guard.tenants.is_empty());
            assert!(guard.users.is_empty());
            assert!(guard.active_sessions.is_empty());
        }
        let _reacquired = limiter
            .acquire(tenant_a, user_a1, Some(session_1), wait)
            .await
            .expect("permit should be acquirable after release");
    }

    #[tokio::test]
    async fn queued_upload_gets_the_next_tenant_slot_before_the_previous_holder_returns() {
        let limiter = Arc::new(UploadConcurrencyLimiter::new(4, 1, 2));
        let tenant = Uuid::now_v7();
        let (busy_user, waiting_user) = (Uuid::now_v7(), Uuid::now_v7());
        let wait = Duration::from_secs(5);

        let held = limiter
            .acquire(tenant, busy_user, None, wait)
            .await
            .expect("first permit");
        let mut waiting = tokio::spawn({
            let limiter = Arc::clone(&limiter);
            async move { limiter.acquire(tenant, waiting_user, None, wait).await }
        });
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut waiting)
                .await
                .is_err(),
            "a full tenant must queue the upload instead of rejecting it"
        );

        // A multipart uploader asks for its next part's slot as soon as it releases the last one.
        drop(held);
        let mut next_part = Box::pin(limiter.acquire(tenant, busy_user, None, wait));
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut next_part)
                .await
                .is_err(),
            "the queued upload must be served first"
        );
        let permit = waiting.await.unwrap().expect("queued upload gets the slot");
        drop(permit);
        drop(next_part.await.expect("slot is passed on"));

        // A waiter that gives up leaves nothing behind.
        let held = limiter
            .acquire(tenant, busy_user, None, wait)
            .await
            .expect("slot is free again");
        let cancelled = limiter.acquire(tenant, waiting_user, Some(Uuid::now_v7()), wait);
        assert!(tokio::time::timeout(Duration::from_millis(20), cancelled)
            .await
            .is_err());
        drop(held);
        let guard = limiter.tracker.lock().unwrap();
        assert!(guard.tenants.is_empty());
        assert!(guard.users.is_empty());
        assert!(guard.active_sessions.is_empty());
    }
}
