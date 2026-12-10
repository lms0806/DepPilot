use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

type SharedResponse<T> = Arc<OnceLock<Result<T, String>>>;

/// One response per key within a scan, including concurrent requests and failures.
/// The map lock is released before network work so unrelated keys run in parallel.
pub(super) struct ScanRequests<K, V> {
    responses: Mutex<HashMap<K, SharedResponse<V>>>,
}

impl<K: Eq + Hash, V: Clone> ScanRequests<K, V> {
    pub(super) fn new() -> Self {
        Self {
            responses: Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn get_or_request(
        &self,
        key: K,
        request: impl FnOnce() -> Result<V, String>,
    ) -> Result<V, String> {
        let response = {
            let mut responses = self
                .responses
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            Arc::clone(responses.entry(key).or_default())
        };
        response.get_or_init(request).clone()
    }
}
