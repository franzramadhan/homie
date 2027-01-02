//! Query results: a TTL cache, the last good result per query (served as
//! stale when a backend fails), and an optional snapshot file so the last
//! known state survives a restart.

use std::{
    collections::HashMap,
    future::Future,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Result;

#[derive(Debug, Clone, Serialize)]
pub struct Envelope {
    pub data: Option<Value>,
    pub fetched_at: Option<String>,
    pub stale: bool,
    pub quiet: bool,
    pub error: Option<String>,
    /// the overview card's status, set by `status::apply` (RFC 0019)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<crate::status::Tone>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    data: Value,
    fetched_at: String,
    #[serde(skip)]
    at: Option<Instant>,
}

/// A failed fetch, handed to the callers that queued behind it.
struct Failure {
    at: Instant,
    error: String,
}

pub struct Cache {
    entries: Mutex<HashMap<String, Entry>>,
    snapshot: Option<PathBuf>,
    dirty: AtomicBool,
    /// One lock per key, so concurrent misses share one fetch (entries are never removed).
    /// The lock holds the last failure, so waiters share it instead of refetching.
    flights: Mutex<HashMap<String, std::sync::Arc<tokio::sync::Mutex<Option<Failure>>>>>,
    /// Bumped by `invalidate`, so live streams re-query right away (RFC 0009)
    changed: tokio::sync::watch::Sender<()>,
}

impl Cache {
    pub fn new(state_dir: Option<PathBuf>) -> Result<Self> {
        let snapshot = state_dir.map(|d| d.join("snapshot.json"));
        let mut entries = HashMap::new();
        if let Some(path) = &snapshot {
            std::fs::create_dir_all(path.parent().unwrap())
                .map_err(|e| format!("state_dir {}: {e}", path.display()))?;
            match std::fs::read(path) {
                Ok(bytes) => match serde_json::from_slice(&bytes) {
                    Ok(e) => entries = e,
                    Err(e) => {
                        tracing::warn!(msg = "snapshot unreadable, starting empty", error = %e)
                    }
                },
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("reading {}: {e}", path.display()).into()),
            }
        }
        Ok(Self {
            entries: Mutex::new(entries),
            snapshot,
            dirty: AtomicBool::new(false),
            flights: Mutex::default(),
            changed: tokio::sync::watch::Sender::new(()),
        })
    }

    /// Fresh cached data, else `fetch`. When `fetch` fails, the last good data
    /// is returned with `stale: true` and the error.
    pub async fn get<F, Fut>(&self, key: &str, ttl: Duration, quiet: bool, fetch: F) -> Envelope
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Value>>,
    {
        let fresh = |entries: &HashMap<String, Entry>| {
            entries
                .get(key)
                .filter(|e| e.at.is_some_and(|at| at.elapsed() < ttl))
                .map(|e| envelope(Some(e), false, quiet, None))
        };
        if let Some(env) = fresh(&self.entries.lock().unwrap()) {
            return env;
        }
        let lock = self
            .flights
            .lock()
            .unwrap()
            .entry(key.to_string())
            .or_default()
            .clone();
        let queued = Instant::now();
        // a caller that waited finds the entry the first one stored, or its failure
        let mut flight = lock.lock().await;
        if let Some(env) = fresh(&self.entries.lock().unwrap()) {
            return env;
        }
        if let Some(f) = flight.as_ref().filter(|f| f.at >= queued) {
            return envelope(
                self.entries.lock().unwrap().get(key),
                true,
                quiet,
                Some(f.error.clone()),
            );
        }
        let started = Instant::now();
        let result = fetch().await;
        let secs = started.elapsed().as_secs_f64();
        let ms = (secs * 1000.0) as u64;
        let mut entries = self.entries.lock().unwrap();
        match result {
            Ok(data) => {
                tracing::debug!(msg = "query", source = key, ms, status = "ok");
                crate::metrics::query(key, "ok", secs);
                let entry = Entry {
                    data,
                    fetched_at: jiff::Timestamp::now().to_string(),
                    at: Some(Instant::now()),
                };
                let env = envelope(Some(&entry), false, quiet, None);
                entries.insert(key.to_string(), entry);
                self.dirty.store(true, Ordering::Relaxed);
                *flight = None;
                env
            }
            Err(e) => {
                let status = if quiet {
                    "quiet"
                } else if entries.contains_key(key) {
                    "stale"
                } else {
                    "error"
                };
                crate::metrics::query(key, status, secs);
                if quiet {
                    tracing::debug!(msg = "query", source = key, ms, status, error = %e);
                } else {
                    tracing::warn!(msg = "query", source = key, ms, status, error = %e);
                }
                *flight = Some(Failure {
                    at: Instant::now(),
                    error: e.to_string(),
                });
                envelope(entries.get(key), true, quiet, Some(e.to_string()))
            }
        }
    }

    /// Drops cached results for `prefix` and the keys below it (`k8s:prod`
    /// matches `k8s:prod:role:x`, not `k8s:prod-b`; a trailing `:` is
    /// ignored), so the next poll after an action shows its effect.
    pub fn invalidate(&self, prefix: &str) {
        let p = prefix.trim_end_matches(':');
        for e in self.entries.lock().unwrap().iter_mut().filter(|(k, _)| {
            k.strip_prefix(p)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
        }) {
            e.1.at = None;
        }
        self.changed.send_replace(());
    }

    /// Wakes when `invalidate` runs.
    pub fn subscribe(&self) -> tokio::sync::watch::Receiver<()> {
        self.changed.subscribe()
    }

    /// Writes the snapshot file at most every 30 s, only when something changed.
    pub async fn persist_loop(&self) {
        let Some(path) = &self.snapshot else { return };
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        loop {
            tick.tick().await;
            if !self.dirty.swap(false, Ordering::Relaxed) {
                continue;
            }
            let bytes =
                serde_json::to_vec(&*self.entries.lock().unwrap()).expect("JSON values serialize");
            let tmp = path.with_extension("json.tmp");
            // 0600: the snapshot lists the lab's hosts, guests and alerts
            let written = async {
                tokio::fs::write(&tmp, bytes).await?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    tokio::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
                        .await?;
                }
                tokio::fs::rename(&tmp, path).await
            }
            .await;
            if let Err(e) = written {
                tracing::warn!(msg = "snapshot write failed", path = %path.display(), error = %e);
            }
        }
    }
}

fn envelope(e: Option<&Entry>, stale: bool, quiet: bool, error: Option<String>) -> Envelope {
    Envelope {
        data: e.map(|e| e.data.clone()),
        fetched_at: e.map(|e| e.fetched_at.clone()),
        stale: stale && e.is_some(),
        quiet,
        error,
        tone: None,
        reasons: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn stale_fallback_and_snapshot() {
        let dir = std::env::temp_dir().join(format!("homie-cache-test-{}", std::process::id()));
        let cache = Cache::new(Some(dir.clone())).unwrap();
        let ttl = Duration::from_secs(60);

        let ok = cache
            .get("pve:lab", ttl, false, || async { Ok(json!({"n": 1})) })
            .await;
        assert_eq!(ok.data, Some(json!({"n": 1})));
        assert!(!ok.stale);

        // within the TTL the fetch is not called
        let hit = cache
            .get("pve:lab", ttl, false, || async {
                Err("must not run".into())
            })
            .await;
        assert!(hit.error.is_none());

        cache.invalidate("pve:");
        let failed = cache
            .get("pve:lab", ttl, true, || async { Err("down".into()) })
            .await;
        assert!(failed.stale && failed.quiet);
        assert_eq!(failed.data, Some(json!({"n": 1})));
        assert_eq!(failed.error.as_deref(), Some("down"));

        let never = cache
            .get("k8s:x", ttl, false, || async { Err("down".into()) })
            .await;
        assert!(never.data.is_none() && !never.stale);

        // snapshot round trip: loaded entries are always refetched, and served when that fails
        std::fs::write(
            dir.join("snapshot.json"),
            serde_json::to_vec(&*cache.entries.lock().unwrap()).unwrap(),
        )
        .unwrap();
        let reloaded = Cache::new(Some(dir.clone())).unwrap();
        let after = reloaded
            .get("pve:lab", ttl, false, || async { Err("still down".into()) })
            .await;
        assert!(after.stale);
        assert_eq!(after.data, Some(json!({"n": 1})));
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn tmp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("homie-cache-{name}-{}", std::process::id()))
    }

    #[tokio::test]
    async fn invalidate_wakes_subscribers() {
        let cache = Cache::new(None).unwrap();
        let mut rx = cache.subscribe();
        assert!(!rx.has_changed().unwrap());
        cache.invalidate("nothing:");
        assert!(rx.has_changed().unwrap());
        rx.mark_unchanged();
        // without a snapshot file the loop has nothing to do
        cache.persist_loop().await;
    }

    #[tokio::test]
    async fn concurrent_misses_fetch_once() {
        let cache = Cache::new(None).unwrap();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let fetch = || async {
            calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(50)).await;
            Ok(json!({"n": 1}))
        };
        let ttl = Duration::from_secs(60);
        let (a, b) = tokio::join!(
            cache.get("k8s:prod", ttl, false, fetch),
            cache.get("k8s:prod", ttl, false, fetch)
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(a.data, Some(json!({"n": 1})));
        assert_eq!(b.data, Some(json!({"n": 1})));
    }

    #[tokio::test]
    async fn concurrent_misses_share_a_failure() {
        let cache = Cache::new(None).unwrap();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let fetch = || async {
            calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(50)).await;
            Err("down".into())
        };
        let ttl = Duration::from_secs(60);
        let (a, b, c) = tokio::join!(
            cache.get("k8s:prod", ttl, false, fetch),
            cache.get("k8s:prod", ttl, false, fetch),
            cache.get("k8s:prod", ttl, false, fetch)
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        for env in [a, b, c] {
            assert_eq!(env.error.as_deref(), Some("down"));
        }
        // a later caller retries
        cache.get("k8s:prod", ttl, false, fetch).await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn invalidate_matches_whole_segments() {
        let cache = Cache::new(None).unwrap();
        let ttl = Duration::from_secs(60);
        for k in ["k8s:prod", "k8s:prod:role:viewer", "k8s:prod-b"] {
            cache.get(k, ttl, false, || async { Ok(json!(1)) }).await;
        }
        cache.invalidate("k8s:prod");
        let fresh = |k: &str| cache.entries.lock().unwrap()[k].at.is_some();
        assert!(!fresh("k8s:prod"));
        assert!(!fresh("k8s:prod:role:viewer"));
        assert!(fresh("k8s:prod-b"));
        // a trailing colon still means the whole family
        cache.invalidate("k8s:");
        assert!(!fresh("k8s:prod-b"));
    }

    #[test]
    fn unreadable_snapshots() {
        let dir = tmp("garbage");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("snapshot.json"), "{not json").unwrap();
        let cache = Cache::new(Some(dir.clone())).unwrap();
        assert!(cache.entries.lock().unwrap().is_empty());
        std::fs::remove_file(dir.join("snapshot.json")).unwrap();

        std::fs::create_dir_all(dir.join("snapshot.json")).unwrap();
        let e = Cache::new(Some(dir.clone())).err().unwrap().to_string();
        assert!(e.starts_with("reading "), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();

        // state_dir below a regular file cannot be created
        std::fs::write(&dir, "file").unwrap();
        let e = Cache::new(Some(dir.join("sub"))).err().unwrap().to_string();
        assert!(e.starts_with("state_dir "), "{e}");
        std::fs::remove_file(dir).unwrap();
    }

    /// Runs `persist_loop` until its first (immediate) tick has taken the dirty flag.
    async fn first_tick(cache: std::sync::Arc<Cache>) {
        let task = tokio::spawn({
            let cache = cache.clone();
            async move { cache.persist_loop().await }
        });
        for _ in 0..200 {
            if !cache.dirty.load(Ordering::Relaxed) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // let the write finish
        tokio::time::sleep(Duration::from_millis(100)).await;
        task.abort();
    }

    #[tokio::test]
    async fn persist_loop_writes_snapshot() {
        let dir = tmp("persist");
        let cache = std::sync::Arc::new(Cache::new(Some(dir.clone())).unwrap());
        cache
            .get("pve:lab", Duration::from_secs(60), false, || async {
                Ok(json!({"n": 2}))
            })
            .await;
        first_tick(cache.clone()).await;
        let path = dir.join("snapshot.json");
        let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["pve:lab"]["data"], json!({"n": 2}));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();

        // a failed write is logged, the loop keeps going
        let cache = std::sync::Arc::new(Cache::new(Some(dir.clone())).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
        cache
            .get("k8s:x", Duration::from_secs(60), false, || async {
                Ok(json!(1))
            })
            .await;
        first_tick(cache.clone()).await;
        assert!(!dir.exists());
    }
}
