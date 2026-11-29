use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

pub type SharedCache<V> = std::sync::LazyLock<std::sync::Mutex<TextCache<V>>>;

pub struct TextCache<V> {
    entries: HashMap<u64, (u64, Arc<V>)>,
    tick: u64,
    capacity: usize,
}

pub fn key_of(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

impl<V> TextCache<V> {
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: HashMap::new(),
            tick: 0,
            capacity: capacity.max(1),
        }
    }

    pub fn get(&mut self, key: u64) -> Option<Arc<V>> {
        self.tick += 1;
        let tick = self.tick;
        self.entries.get_mut(&key).map(|entry| {
            entry.0 = tick;
            entry.1.clone()
        })
    }

    pub fn insert(&mut self, key: u64, value: Arc<V>) {
        self.tick += 1;
        if self.entries.len() >= self.capacity {
            let mut ages: Vec<(u64, u64)> = self.entries.iter().map(|(k, (t, _))| (*t, *k)).collect();
            ages.sort_unstable();
            for (_, old) in ages.into_iter().take(self.capacity / 4 + 1) {
                self.entries.remove(&old);
            }
        }
        self.entries.insert(key, (self.tick, value));
    }
}

pub fn cached<V>(cache: &std::sync::Mutex<TextCache<V>>, key: u64, compute: impl FnOnce() -> V) -> Arc<V> {
    if let Some(hit) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(key) {
        return hit;
    }
    let value = Arc::new(compute());
    cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, value.clone());
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_recent_entries_and_evicts_old_ones() {
        let cache = std::sync::Mutex::new(TextCache::new(4));
        let mut computed = 0;
        for round in 0..2 {
            for i in 0..3u64 {
                let value = cached(&cache, key_of(i), || {
                    computed += 1;
                    i * 10
                });
                assert_eq!(*value, i * 10, "round {round}");
            }
        }
        assert_eq!(computed, 3);
        for i in 3..10u64 {
            cached(&cache, key_of(i), || i);
        }
        assert!(cache.lock().unwrap().entries.len() <= 4);
        assert_eq!(*cached(&cache, key_of(9u64), || 0), 9);
    }
}
