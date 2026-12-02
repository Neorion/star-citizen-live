//! Fan-out of [`BusMessage`]s to every subscriber without ever blocking the
//! engine. Each subscriber has a bounded queue; when it is full the message is
//! dropped for that subscriber and the subscriber is marked lagged. When it
//! has room again it first receives the latest `LogStatus` and
//! `HistoryUpdated` (the state messages), so it can resync, then live
//! messages resume.

use gc_model::BusMessage;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::Mutex;

/// Per-subscriber queue length.
pub const SUBSCRIBER_QUEUE: usize = 1024;

struct Sub {
    tx: SyncSender<BusMessage>,
    dropped: u64,
}

#[derive(Default)]
struct Inner {
    subs: Vec<Sub>,
    last_history: Option<BusMessage>,
    last_log: Option<BusMessage>,
    dropped_total: u64,
}

#[derive(Default)]
pub struct Bus {
    inner: Mutex<Inner>,
}

impl Bus {
    pub fn subscribe(&self) -> Receiver<BusMessage> {
        let (tx, rx) = sync_channel(SUBSCRIBER_QUEUE);
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        // A new subscriber starts from the current state.
        for m in [&g.last_log, &g.last_history].into_iter().flatten() {
            let _ = tx.try_send(m.clone());
        }
        g.subs.push(Sub { tx, dropped: 0 });
        rx
    }

    pub fn has_subscribers(&self) -> bool {
        !self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .subs
            .is_empty()
    }

    /// Messages dropped because a subscriber was full, since start.
    #[cfg(test)]
    pub fn dropped_total(&self) -> u64 {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .dropped_total
    }

    pub fn publish(&self, msg: BusMessage) {
        self.publish_all(std::iter::once(msg));
    }

    /// Publish several messages under one lock.
    pub fn publish_all(&self, msgs: impl IntoIterator<Item = BusMessage>) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let inner = &mut *g;
        for msg in msgs {
            match &msg {
                BusMessage::HistoryUpdated(_) => inner.last_history = Some(msg.clone()),
                BusMessage::LogStatus { .. } => inner.last_log = Some(msg.clone()),
                _ => {}
            }
            if inner.subs.is_empty() {
                continue;
            }
            let resync: Vec<BusMessage> = [&inner.last_log, &inner.last_history]
                .into_iter()
                .flatten()
                .cloned()
                .collect();
            let mut dropped_now = 0u64;
            inner.subs.retain_mut(|s| {
                if s.dropped > 0 {
                    // Lag marker: state first, then live messages again.
                    for m in &resync {
                        match s.tx.try_send(m.clone()) {
                            Ok(()) => {}
                            Err(TrySendError::Full(_)) => {
                                s.dropped += 1;
                                dropped_now += 1;
                                return true;
                            }
                            Err(TrySendError::Disconnected(_)) => return false,
                        }
                    }
                    s.dropped = 0;
                }
                match s.tx.try_send(msg.clone()) {
                    Ok(()) => true,
                    Err(TrySendError::Full(_)) => {
                        s.dropped += 1;
                        dropped_now += 1;
                        true
                    }
                    Err(TrySendError::Disconnected(_)) => false,
                }
            });
            inner.dropped_total += dropped_now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_model::Counts;

    #[test]
    fn slow_subscriber_never_blocks_and_resyncs() {
        let bus = Bus::default();
        let slow = bus.subscribe();
        let fast = bus.subscribe();
        bus.publish(BusMessage::HistoryUpdated(Counts::default()));
        for i in 0..(SUBSCRIBER_QUEUE as u32 * 2) {
            bus.publish(BusMessage::ArchiveProgress { done: i, total: 0 });
            // Drain the fast one so it never lags.
            while fast.try_recv().is_ok() {}
        }
        assert!(bus.dropped_total() > 0);
        // Slow subscriber: its queue is full of the first messages.
        let mut n = 0;
        while slow.try_recv().is_ok() {
            n += 1;
        }
        assert_eq!(n, SUBSCRIBER_QUEUE);
        bus.publish(BusMessage::ArchiveProgress { done: 7, total: 7 });
        // Resync marker (latest state) comes before the next live message.
        assert!(matches!(slow.try_recv(), Ok(BusMessage::HistoryUpdated(_))));
        assert!(matches!(
            slow.try_recv(),
            Ok(BusMessage::ArchiveProgress { done: 7, .. })
        ));
    }

    #[test]
    fn dropped_receivers_are_removed() {
        let bus = Bus::default();
        let rx = bus.subscribe();
        drop(rx);
        bus.publish(BusMessage::ArchiveProgress { done: 1, total: 1 });
        assert!(!bus.has_subscribers());
    }
}
