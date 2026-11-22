use super::protocol::ServerEvent;
use chrono::Utc;
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tokio::sync::broadcast;

pub struct EventBus {
    sender: broadcast::Sender<ServerEvent>,
    buffer: Arc<Mutex<Vec<ServerEvent>>>,
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity);
        Self {
            sender,
            buffer: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ServerEvent> {
        self.sender.subscribe()
    }

    pub fn publish(&self, topic: &str, data: Value) {
        let event = ServerEvent {
            topic: topic.to_string(),
            data,
            timestamp: Utc::now().to_rfc3339(),
        };
        let _ = self.sender.send(event.clone());
        if let Ok(mut buf) = self.buffer.lock() {
            buf.push(event);
        }
    }

    /// Merges buffered events (throttling duplicate quote ticks) and returns batch
    pub fn flush_batch(&self) -> Vec<ServerEvent> {
        let mut buf = match self.buffer.lock() {
            Ok(b) => b,
            Err(_) => return Vec::new(),
        };

        if buf.is_empty() {
            return Vec::new();
        }

        // Deduplicate quote.tick by symbol within the batch
        let mut quote_map: HashMap<String, ServerEvent> = HashMap::new();
        let mut non_quote_events: Vec<ServerEvent> = Vec::new();

        for event in buf.drain(..) {
            if event.topic == "quote.tick" {
                if let Some(sym) = event.data["symbol"].as_str() {
                    quote_map.insert(sym.to_string(), event);
                    continue;
                }
            }
            non_quote_events.push(event);
        }

        let mut final_batch = non_quote_events;
        for (_, tick) in quote_map {
            final_batch.push(tick);
        }

        final_batch
    }
}
