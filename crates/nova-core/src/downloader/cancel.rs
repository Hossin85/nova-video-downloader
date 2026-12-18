//! Cooperative cancellation token based on a `tokio::sync::watch` channel.

use std::sync::Arc;

use tokio::sync::watch;

/// Cheap, cloneable cancellation signal. Clones share the same state; `cancel`
/// wakes every waiter and is safe to call multiple times.
#[derive(Clone)]
pub struct CancelToken {
    rx: watch::Receiver<bool>,
    tx: Arc<watch::Sender<bool>>,
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelToken {
    pub fn new() -> Self {
        let (tx, rx) = watch::channel(false);
        Self { rx, tx: Arc::new(tx) }
    }

    /// Signal cancellation to every holder of a clone.
    pub fn cancel(&self) {
        let _ = self.tx.send(true);
    }

    /// Non-async check.
    pub fn is_cancelled(&self) -> bool {
        *self.rx.borrow()
    }

    /// Await until cancelled (returns immediately when already cancelled).
    pub async fn cancelled(&self) {
        let mut rx = self.rx.clone();
        if *rx.borrow() {
            return;
        }
        while rx.changed().await.is_ok() {
            if *rx.borrow() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn cancel_wakes_waiters() {
        let token = CancelToken::new();
        let t2 = token.clone();
        let handle = tokio::spawn(async move {
            tokio::select! {
                _ = t2.cancelled() => "cancelled",
                _ = tokio::time::sleep(Duration::from_secs(5)) => "timeout",
            }
        });
        tokio::time::sleep(Duration::from_millis(30)).await;
        token.cancel();
        assert_eq!(handle.await.unwrap(), "cancelled");
    }

    #[tokio::test]
    async fn already_cancelled_returns_fast() {
        let token = CancelToken::new();
        token.cancel();
        assert!(token.is_cancelled());
        token.cancelled().await; // must not hang
    }
}
