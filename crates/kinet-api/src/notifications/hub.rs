//! Wakes the MCP event streams of this API instance when a user gets a notification.
//!
//! Every notification is announced with PostgreSQL `NOTIFY` in the transaction that stores it, so
//! it reaches the streams of all instances, and only once it can be read.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sqlx::postgres::PgListener;
use sqlx::PgPool;
use tokio::sync::{broadcast, watch};
use uuid::Uuid;

/// PostgreSQL channel whose payloads are the IDs of users with a new notification.
pub(crate) const CHANNEL: &str = "kinet_notifications";
const RECONNECT_DELAY: Duration = Duration::from_secs(5);
/// Wake-ups a slow stream may fall behind before it just reads everything there is.
const WAKE_BUFFER: usize = 1024;

/// Event streams one user may have open on one API instance.
pub const MAX_STREAMS_PER_USER: usize = 5;
/// Event streams all users of one tenant may have open on one API instance.
pub const MAX_STREAMS_PER_TENANT: usize = 50;

/// The event streams of this API instance: wakes them, limits them, and ends them on shutdown.
#[derive(Debug)]
pub struct NotificationHub {
    /// The user to wake, or `None` for everyone.
    wakes: broadcast::Sender<Option<Uuid>>,
    closed: watch::Sender<bool>,
    /// Number of open streams by user ID and by tenant ID.
    open: Mutex<HashMap<Uuid, usize>>,
}

impl Default for NotificationHub {
    fn default() -> Self {
        Self {
            wakes: broadcast::Sender::new(WAKE_BUFFER),
            closed: watch::Sender::new(false),
            open: Mutex::default(),
        }
    }
}

impl NotificationHub {
    /// Start waking streams on the announcements of all API instances. This keeps one connection
    /// of `pool` busy. While PostgreSQL is unreachable, streams read on their heartbeats only.
    pub fn spawn_listener(self: &Arc<Self>, pool: PgPool) -> tokio::task::JoinHandle<()> {
        let hub = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                match hub.listen(&pool).await {
                    Err(sqlx::Error::PoolClosed) => return,
                    Err(err) => tracing::warn!(error = ?err, "listening for notifications failed"),
                    Ok(()) => {}
                }
                tokio::time::sleep(RECONNECT_DELAY).await;
            }
        })
    }

    async fn listen(&self, pool: &PgPool) -> Result<(), sqlx::Error> {
        let mut listener = PgListener::connect_with(pool).await?;
        listener.listen(CHANNEL).await?;
        loop {
            // Announcements may have been missed before this point, and when the connection was
            // lost, which `try_recv` reports as `None` before it reconnects.
            let _ = self.wakes.send(None);
            while let Some(announcement) = listener.try_recv().await? {
                if let Ok(user_id) = Uuid::parse_str(announcement.payload()) {
                    let _ = self.wakes.send(Some(user_id));
                }
            }
        }
    }

    /// End all streams, now and in the future, so that the server can shut down.
    pub fn close(&self) {
        self.closed.send_replace(true);
    }

    /// Take a place for a stream of the user. If there is none left, returns which limit was
    /// reached, `user` or `tenant`, and its value.
    pub(crate) fn open_stream(
        self: &Arc<Self>,
        tenant_id: Uuid,
        user_id: Uuid,
    ) -> Result<HubStream, (&'static str, usize)> {
        let mut open = self.lock_open();
        let count = |id| open.get(&id).copied().unwrap_or(0);
        if count(user_id) >= MAX_STREAMS_PER_USER {
            return Err(("user", MAX_STREAMS_PER_USER));
        }
        if count(tenant_id) >= MAX_STREAMS_PER_TENANT {
            return Err(("tenant", MAX_STREAMS_PER_TENANT));
        }
        for id in [user_id, tenant_id] {
            *open.entry(id).or_default() += 1;
        }
        drop(open);
        Ok(HubStream {
            wakes: self.wakes.subscribe(),
            closed: self.closed.subscribe(),
            hub: Arc::clone(self),
            tenant_id,
            user_id,
        })
    }

    fn lock_open(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, usize>> {
        self.open
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The place of one event stream in the hub, given up on drop.
#[derive(Debug)]
pub(crate) struct HubStream {
    hub: Arc<NotificationHub>,
    wakes: broadcast::Receiver<Option<Uuid>>,
    closed: watch::Receiver<bool>,
    tenant_id: Uuid,
    user_id: Uuid,
}

impl HubStream {
    /// Wait until the user may have a new notification. Returns false if the stream has to end.
    pub(crate) async fn woken(&mut self) -> bool {
        loop {
            let wake = tokio::select! {
                biased;
                _ = self.closed.wait_for(|closed| *closed) => return false,
                wake = self.wakes.recv() => wake,
            };
            match wake {
                Ok(Some(user_id)) if user_id != self.user_id => {}
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {
                    // The read that follows also covers all wake-ups that are queued by now.
                    self.wakes = self.wakes.resubscribe();
                    return true;
                }
                Err(broadcast::error::RecvError::Closed) => return false,
            }
        }
    }
}

impl Drop for HubStream {
    fn drop(&mut self) {
        let mut open = self.hub.lock_open();
        for id in [self.user_id, self.tenant_id] {
            if let Some(count) = open.get_mut(&id) {
                *count -= 1;
                if *count == 0 {
                    open.remove(&id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn streams_are_limited_woken_by_their_user_and_closed() {
        let hub = Arc::new(NotificationHub::default());
        let (tenant, user) = (Uuid::now_v7(), Uuid::now_v7());
        let mut streams: Vec<_> = (0..MAX_STREAMS_PER_USER)
            .map(|_| hub.open_stream(tenant, user).expect("free place"))
            .collect();
        assert_eq!(
            hub.open_stream(tenant, user).err(),
            Some(("user", MAX_STREAMS_PER_USER))
        );
        let mut others: Vec<_> = (MAX_STREAMS_PER_USER..MAX_STREAMS_PER_TENANT)
            .map(|_| {
                let place = hub.open_stream(tenant, Uuid::now_v7());
                place.expect("free place")
            })
            .collect();
        assert_eq!(
            hub.open_stream(tenant, Uuid::now_v7()).err(),
            Some(("tenant", MAX_STREAMS_PER_TENANT))
        );
        assert!(hub.open_stream(Uuid::now_v7(), Uuid::now_v7()).is_ok());

        // Wake-ups that came together lead to one read.
        hub.wakes.send(Some(user)).unwrap();
        hub.wakes.send(Some(user)).unwrap();
        assert!(streams[0].woken().await);
        let again = streams[0].woken();
        assert!(tokio::time::timeout(Duration::from_millis(20), again)
            .await
            .is_err());
        let other = others[0].woken();
        assert!(tokio::time::timeout(Duration::from_millis(20), other)
            .await
            .is_err());
        hub.close();
        assert!(!others[0].woken().await);

        drop((streams, others));
        assert!(hub.lock_open().is_empty());
    }
}
