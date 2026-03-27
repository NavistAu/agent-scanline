use claude_statusline::cache::{
    is_stale, now_secs, read_cache, write_cache_atomic, CacheEntry,
};
use serde_json::json;
use tempfile::TempDir;

fn make_entry(fetched_at: u64, ttl_secs: u64) -> CacheEntry {
    CacheEntry {
        fetched_at,
        ttl_secs,
        data: json!({"key": "value", "num": 42}),
    }
}

#[test]
fn write_and_read_cache() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("test.json");

    let entry = make_entry(now_secs(), 300);
    write_cache_atomic(&path, &entry).expect("write should succeed");

    let loaded = read_cache(&path).expect("read should return Some");
    assert_eq!(loaded.fetched_at, entry.fetched_at);
    assert_eq!(loaded.ttl_secs, entry.ttl_secs);
    assert_eq!(loaded.data, entry.data);
}

#[test]
fn stale_cache_detected() {
    // fetched_at is 1000 seconds in the past, TTL is 300 seconds
    let past = now_secs().saturating_sub(1000);
    let entry = make_entry(past, 300);
    assert!(is_stale(&entry), "entry should be stale");
}

#[test]
fn fresh_cache_not_stale() {
    // fetched_at is now, TTL is 300 seconds
    let entry = make_entry(now_secs(), 300);
    assert!(!is_stale(&entry), "entry should not be stale");
}

#[test]
fn missing_cache_returns_none() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("does_not_exist.json");
    let result = read_cache(&path);
    assert!(result.is_none(), "non-existent file should return None");
}

#[test]
fn atomic_write_does_not_leave_tmp_on_success() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("cache.json");
    let tmp_path = path.with_extension("tmp");

    let entry = make_entry(now_secs(), 300);
    write_cache_atomic(&path, &entry).expect("write should succeed");

    assert!(path.exists(), "final cache file should exist");
    assert!(
        !tmp_path.exists(),
        ".tmp file should be cleaned up after rename"
    );
}
