//! Per-layer fetch status, non-blocking and cleared on recovery (#4086).
//!
//! Tracks when every visible tile of a tile layer failed with a non-routine error (HTTP 400, 401,
//! 403, 5xx, transport refusal, or a style/TileJSON resolution failure) without setting
//! `TileLayer.error`, so the layer keeps drawing and retrying. Any visible tile reaching
//! `State::Ready` clears the entry immediately; routine 404/410 tile absences and pending-only
//! frames leave it untouched.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::source::Spec;

/// The most failing layer specs retained, matching `source::MAX_RESOLVED`.
pub(crate) const MAX_STATUS: usize = 64;

/// Fast-path flag so healthy renders and `map.tiles` queries avoid taking the mutex.
static HAS_ERRORS: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    url: String,
    message: String,
}

fn table() -> &'static Mutex<HashMap<String, Entry>> {
    static T: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    T.get_or_init(Mutex::default)
}

/// Counts of visible tiles evaluated for a layer in one draw pass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FetchOutcome {
    /// Visible tiles that answered `State::Ready`.
    pub ready: usize,
    /// Visible tiles still in flight or dropped (`cache::DROPPED`) awaiting another draw.
    pub pending: usize,
    /// Visible tiles that failed with a non-routine error (not 404/410, not `DROPPED`).
    pub failed: usize,
    /// First non-routine failure text observed among visible tiles.
    pub first_error: Option<String>,
}

impl FetchOutcome {
    /// Combines visible-tile counts from another source of the same layer.
    pub fn merge(&mut self, other: Self) {
        self.ready = self.ready.saturating_add(other.ready);
        self.pending = self.pending.saturating_add(other.pending);
        self.failed = self.failed.saturating_add(other.failed);
        if self.first_error.is_none() {
            self.first_error = other.first_error;
        }
    }

    /// Combines a second pass (`Pass::Labels` after `Pass::Shapes`) that may revisit the same
    /// source: keeps any `Ready` or `Pending` tiles without double-counting already-counted failures.
    pub fn merge_pass(&mut self, other: Self) {
        self.ready = self.ready.saturating_add(other.ready);
        self.pending = self.pending.saturating_add(other.pending);
        if self.failed == 0 {
            self.failed = other.failed;
            if self.first_error.is_none() {
                self.first_error = other.first_error;
            }
        }
    }
}

/// The current non-blocking fetch error recorded for `spec`, if every recent visible fetch failed.
pub fn fetch_error(spec: &Spec) -> Option<String> {
    if !HAS_ERRORS.load(Ordering::Acquire) {
        return None;
    }
    table().lock().unwrap_or_else(|e| e.into_inner()).get(&spec.key()).map(|e| e.message.clone())
}

/// Clears any recorded fetch error for `spec` once a tile (or source with no tiles) loads.
pub fn record_ready(spec: &Spec) {
    if !HAS_ERRORS.load(Ordering::Acquire) {
        return;
    }
    let mut map = table().lock().unwrap_or_else(|e| e.into_inner());
    map.remove(&spec.key());
    if map.is_empty() {
        HAS_ERRORS.store(false, Ordering::Release);
    }
}

/// Records a style, TileJSON, or archive-header resolution failure for `spec`.
pub fn record_source_failed(spec: &Spec, reason: &str) {
    put(spec, format!("the source failed: {reason}"));
}

/// Records that every visible tile of `spec` failed with a non-routine error.
pub fn record_tiles_failed(spec: &Spec, reason: &str, count: usize) {
    let unit = if count == 1 { "tile" } else { "tiles" };
    put(spec, format!("every tile in view failed: {reason} ({count} {unit})"));
}

/// Updates `spec`'s fetch status from one draw pass's visible-tile counts:
/// - Any `Ready` visible tile clears the entry.
/// - Otherwise, when nothing is pending and non-routine failures occurred, records the failure.
/// - Pending-only frames and routine 404/410-only frames change nothing.
pub fn record_outcome(spec: &Spec, outcome: &FetchOutcome) {
    if outcome.ready > 0 {
        record_ready(spec);
    } else if outcome.pending == 0
        && outcome.failed > 0
        && let Some(reason) = outcome.first_error.as_deref()
    {
        record_tiles_failed(spec, reason, outcome.failed);
    }
}

fn put(spec: &Spec, message: String) {
    let key = spec.key();
    let mut map = table().lock().unwrap_or_else(|e| e.into_inner());
    if map.len() >= MAX_STATUS && !map.contains_key(&key) {
        map.clear();
    }
    map.insert(key, Entry { url: spec.url.clone(), message });
    HAS_ERRORS.store(true, Ordering::Release);
}

/// Clears all recorded fetch errors (with `cache::clear`).
pub(crate) fn clear() {
    if !HAS_ERRORS.load(Ordering::Acquire) {
        return;
    }
    let mut map = table().lock().unwrap_or_else(|e| e.into_inner());
    map.clear();
    HAS_ERRORS.store(false, Ordering::Release);
}

/// Drops entries whose layer URL does not satisfy `keep` (with `cache::forget` / `reload_archive`).
pub(crate) fn retain_urls(keep: impl Fn(&str) -> bool) {
    if !HAS_ERRORS.load(Ordering::Acquire) {
        return;
    }
    let mut map = table().lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|_, entry| keep(&entry.url));
    if map.is_empty() {
        HAS_ERRORS.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Kind;

    fn spec(url: &str) -> Spec {
        Spec {
            kind: Kind::Raster,
            url: url.into(),
            subdomains: Vec::new(),
            min_zoom: 0,
            max_zoom: 19,
            tile_size: 256,
            tms: false,
            attribution: String::new(),
            layers: Vec::new(),
            style_layers: String::new(),
            hidden_layers: Vec::new(),
            nearest: false,
        }
    }

    #[test]
    fn records_clears_caps_and_resets_with_cache() {
        let _turn = crate::cache::turn();
        crate::cache::clear();

        let a = spec("https://status-a.example/{z}/{x}/{y}.png");
        let b = spec("https://status-b.example/{z}/{x}/{y}.png");
        assert_eq!(fetch_error(&a), None);

        // Pending-only draw leaves status untouched.
        record_outcome(&a, &FetchOutcome { ready: 0, pending: 4, failed: 0, first_error: None });
        assert_eq!(fetch_error(&a), None);

        // Non-routine failure of every tile in view is recorded with plain wording.
        record_outcome(&a, &FetchOutcome { ready: 0, pending: 0, failed: 9, first_error: Some("http status: 400".into()) });
        assert_eq!(fetch_error(&a).as_deref(), Some("every tile in view failed: http status: 400 (9 tiles)"));

        // Pending-only draw while failing preserves the recorded error.
        record_outcome(&a, &FetchOutcome { ready: 0, pending: 2, failed: 0, first_error: None });
        assert_eq!(fetch_error(&a).as_deref(), Some("every tile in view failed: http status: 400 (9 tiles)"));

        // Singular count uses "tile".
        record_outcome(&a, &FetchOutcome { ready: 0, pending: 0, failed: 1, first_error: Some("http status: 500".into()) });
        assert_eq!(fetch_error(&a).as_deref(), Some("every tile in view failed: http status: 500 (1 tile)"));

        // Partial success (any Ready visible tile) clears immediately.
        record_outcome(&a, &FetchOutcome { ready: 1, pending: 0, failed: 3, first_error: Some("http status: 400".into()) });
        assert_eq!(fetch_error(&a), None);

        // Source resolution failure uses "the source failed: …" and clears on record_ready.
        record_source_failed(&a, "http status: 403");
        assert_eq!(fetch_error(&a).as_deref(), Some("the source failed: http status: 403"));
        record_ready(&a);
        assert_eq!(fetch_error(&a), None);

        // `cache::forget` drops only that URL's entry; `cache::clear` drops all.
        record_tiles_failed(&a, "http status: 400", 4);
        record_tiles_failed(&b, "http status: 502", 2);
        crate::cache::forget(&a.url);
        assert_eq!(fetch_error(&a), None);
        assert_eq!(fetch_error(&b).as_deref(), Some("every tile in view failed: http status: 502 (2 tiles)"));
        crate::cache::clear();
        assert_eq!(fetch_error(&b), None);

        // Table stays bounded at MAX_STATUS.
        for i in 0..=MAX_STATUS {
            let s = spec(&format!("https://cap-{i}.example/{{z}}/{{x}}/{{y}}.png"));
            record_tiles_failed(&s, "http status: 400", 2);
        }
        let latest = spec(&format!("https://cap-{MAX_STATUS}.example/{{z}}/{{x}}/{{y}}.png"));
        let oldest = spec("https://cap-0.example/{z}/{x}/{y}.png");
        assert!(fetch_error(&latest).is_some());
        assert_eq!(fetch_error(&oldest), None, "evicted when past MAX_STATUS");
        assert!(table().lock().unwrap().len() <= MAX_STATUS);

        crate::cache::clear();
    }
}
