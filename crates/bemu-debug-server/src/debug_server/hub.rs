//! The events of the debugger, for those who listen to them.

use super::*;

/// One SSE client: the events waiting to be written to it.
pub(super) struct SseClient {
    topics: Option<Vec<String>>,
    queue: Arc<(Mutex<SseQueue>, Condvar)>,
}

/// The events published to one subscriber ([`DebugServer::subscribe_events`]).
#[doc(hidden)]
pub struct EventSubscription(pub(super) Arc<(Mutex<SseQueue>, Condvar)>);

impl EventSubscription {
    /// The events published since the previous call, as `/api/events` streams them.
    pub fn drain(&self) -> Vec<String> {
        self.0 .0.lock().unwrap().events.drain(..).collect()
    }
}

#[derive(Default)]
pub(super) struct SseQueue {
    pub(super) events: VecDeque<String>,
    pub(super) closed: bool,
}

/// The Server-Sent Events clients, shared by the HTTP thread (which adds
/// them) and the emulation thread (which publishes).
#[derive(Clone, Default)]
pub(crate) struct EventHub {
    clients: Arc<Mutex<Vec<SseClient>>>,
}

/// AMSpiriT's limits: 8 clients, 32 queued events each (oldest dropped).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))] // the HTTP server is the desktop's
pub(super) const MAX_SSE_CLIENTS: usize = 8;

pub(super) const MAX_SSE_QUEUE: usize = 32;

#[cfg_attr(target_arch = "wasm32", allow(dead_code))] // the HTTP server is the desktop's
pub(super) const SSE_HEARTBEAT: Duration = Duration::from_secs(15);

/// `frame` events are sent every 10 frames (~5Hz).
pub(super) const FRAME_EVENT_EVERY: u64 = 10;

impl EventHub {
    pub(super) fn has_clients(&self) -> bool {
        !self.clients.lock().unwrap().is_empty()
    }

    pub(super) fn publish<T: serde::Serialize>(&self, topic: &str, data: &T) {
        let mut clients = self.clients.lock().unwrap();
        clients.retain(|client| !client.queue.0.lock().unwrap().closed);
        let mut message = None;
        for client in clients.iter() {
            if client
                .topics
                .as_ref()
                .is_some_and(|topics| !topics.iter().any(|t| t == topic))
            {
                continue;
            }
            let message = message.get_or_insert_with(|| {
                let data = serde_json::to_string(data).expect("the events are JSON");
                format!("event: {topic}\ndata: {data}\n\n")
            });
            let (queue, ready) = &*client.queue;
            let mut queue = queue.lock().unwrap();
            queue.events.push_back(message.clone());
            if queue.events.len() > MAX_SSE_QUEUE {
                queue.events.pop_front();
            }
            ready.notify_one();
        }
    }

    pub(super) fn subscribe(&self, topics: Option<Vec<String>>) -> Option<Arc<(Mutex<SseQueue>, Condvar)>> {
        let mut clients = self.clients.lock().unwrap();
        clients.retain(|client| !client.queue.0.lock().unwrap().closed);
        if clients.len() >= MAX_SSE_CLIENTS {
            return None;
        }
        let queue = Arc::new((Mutex::new(SseQueue::default()), Condvar::new()));
        clients.push(SseClient {
            topics,
            queue: Arc::clone(&queue),
        });
        Some(queue)
    }
}
