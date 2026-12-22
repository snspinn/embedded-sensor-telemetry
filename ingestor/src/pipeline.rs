use std::time::{Duration, UNIX_EPOCH};

use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;

use crate::serial::Received;
use crate::store::Store;

const MAX_BATCH: usize = 1000;
const FLUSH_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Debug, PartialEq)]
pub enum SeqEvent {
    InOrder,
    Gap { missing: u32 },
    Reset { last: u32 },
}

#[derive(Default)]
pub struct SeqTracker {
    last: Option<u32>,
}

impl SeqTracker {
    pub fn observe(&mut self, seq: u32) -> SeqEvent {
        let event = match self.last {
            None => SeqEvent::InOrder,
            Some(last) if seq == last.wrapping_add(1) => SeqEvent::InOrder,
            Some(last) if seq > last => SeqEvent::Gap {
                missing: seq - last - 1,
            },
            Some(last) => SeqEvent::Reset { last },
        };
        self.last = Some(seq);
        event
    }
}

pub async fn run(mut rx: mpsc::Receiver<Received>, store: Store) {
    let mut tracker = SeqTracker::default();
    let mut batch = Vec::with_capacity(MAX_BATCH);
    let mut tick = tokio::time::interval(FLUSH_INTERVAL);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let start = batch.len();
        tokio::select! {
            n = rx.recv_many(&mut batch, MAX_BATCH - start) => {
                if n == 0 {
                    break;
                }
                for received in &batch[start..] {
                    observe(&mut tracker, received);
                }
                if batch.len() >= MAX_BATCH {
                    flush(&store, &mut batch).await;
                }
            }
            _ = tick.tick() => flush(&store, &mut batch).await,
        }
    }
    flush(&store, &mut batch).await;
}

fn observe(tracker: &mut SeqTracker, received: &Received) {
    let seq = received.frame.seq.0;
    match tracker.observe(seq) {
        SeqEvent::InOrder => {}
        SeqEvent::Gap { missing } => {
            eprintln!("Sequence gap: {missing} frame(s) missing before seq {seq}")
        }
        SeqEvent::Reset { last } => eprintln!("Sequence reset: seq {seq} after {last}"),
    }
    let ms = received
        .received_at
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    println!("{ms} {}", received.frame);
}

async fn flush(store: &Store, batch: &mut Vec<Received>) {
    let (Some(first), Some(last)) = (batch.first(), batch.last()) else {
        return;
    };
    if let Err(e) = store.insert_batch(batch).await {
        eprintln!(
            "Failed to store {} frame(s), seq {}..={}: {e}",
            batch.len(),
            first.frame.seq.0,
            last.frame.seq.0
        );
    }
    batch.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_gaps_and_resets() {
        let mut tracker = SeqTracker::default();
        let events: Vec<_> = [5, 6, 9, 10, 1, 2]
            .into_iter()
            .map(|seq| tracker.observe(seq))
            .collect();

        assert_eq!(
            events,
            vec![
                SeqEvent::InOrder,
                SeqEvent::InOrder,
                SeqEvent::Gap { missing: 2 },
                SeqEvent::InOrder,
                SeqEvent::Reset { last: 10 },
                SeqEvent::InOrder,
            ]
        );
    }
}
