//! A02 + A16: missing file, corrupt content and transient I/O failure must stay
//! distinguishable. A transient read failure or a failed quarantine keeps the
//! store read-only and reports an error instead of silently replacing bytes.

use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use usage_engine::session_labels::{LabelError, SessionLabels, FILE};
use usage_engine::store::Store;
use usage_engine::store_io::load;

fn temp_root(tag: &str) -> PathBuf {
    let suffix: String = rand::random::<[u8; 6]>().iter().map(|b| format!("{b:02x}")).collect();
    let root = std::env::temp_dir().join(format!("usage-engine-{tag}-{suffix}"));
    fs::create_dir_all(&root).unwrap();
    root
}

fn key(letter: char) -> String {
    std::iter::repeat_n(letter, 64).collect()
}

#[test]
fn load_non_ledger_transient_io_failure_is_read_only() {
    let root = temp_root("io-nonledger");
    // A directory at the file path is a non-ENOENT read failure on every platform.
    let file = root.join("preferences.json");
    fs::create_dir(&file).unwrap();
    let mut recovered = Vec::new();
    let result = load(&file, json!({"enabled": true}), Some(&mut recovered), false);
    assert_eq!(result.unwrap_err(), "LOCAL_STORAGE_INVALID");
    assert!(recovered.is_empty(), "transient I/O failure must not quarantine");
    assert!(file.is_dir(), "the obstacle must stay untouched");
    assert!(!root.join("quarantine").exists());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn load_ledger_transient_io_failure_is_read_only() {
    let root = temp_root("io-ledger");
    let file = root.join("statistics.json");
    fs::create_dir(&file).unwrap();
    let mut recovered = Vec::new();
    let result = load(&file, json!({"version": 1}), Some(&mut recovered), true);
    assert_eq!(result.unwrap_err(), "LOCAL_STORAGE_INVALID");
    assert!(recovered.is_empty(), "transient I/O failure must not quarantine");
    assert!(file.is_dir());
    assert!(!root.join("quarantine").exists());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn store_new_refuses_transient_ledger_failure_without_overwrite() {
    let root = temp_root("io-store");
    let obstacle = root.join("statistics.json");
    fs::create_dir(&obstacle).unwrap();
    let dir = root.to_str().unwrap();
    assert_eq!(Store::new(dir, &json!({})).err().unwrap(), "LOCAL_STORAGE_INVALID");
    assert!(obstacle.is_dir(), "no fresh ledger may replace the unreadable one");
    assert!(!root.join("quarantine").exists());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn load_quarantine_failure_keeps_original_bytes() {
    let root = temp_root("qfail-load");
    let file = root.join("preferences.json");
    fs::write(&file, "{bad").unwrap();
    // A regular file named `quarantine` blocks the quarantine directory.
    fs::write(root.join("quarantine"), "blocker").unwrap();
    let mut recovered = Vec::new();
    let result = load(&file, json!({"enabled": true}), Some(&mut recovered), false);
    assert_eq!(result.unwrap_err(), "LOCAL_STORAGE_INVALID");
    assert_eq!(fs::read_to_string(&file).unwrap(), "{bad", "failed quarantine must keep the old bytes in place");
    assert_eq!(fs::read_to_string(root.join("quarantine")).unwrap(), "blocker");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn store_new_invalid_state_quarantine_failure_keeps_bytes() {
    let root = temp_root("qfail-state");
    let file = root.join("statistics.json");
    // Valid JSON but an invalid ledger shape: the quarantine branch must not
    // fall through to a fresh ledger when the quarantine itself fails.
    fs::write(&file, "{\"version\":1}").unwrap();
    fs::write(root.join("quarantine"), "blocker").unwrap();
    let dir = root.to_str().unwrap();
    assert_eq!(Store::new(dir, &json!({})).err().unwrap(), "LOCAL_STORAGE_INVALID");
    assert_eq!(fs::read_to_string(&file).unwrap(), "{\"version\":1}");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn store_new_workbench_quarantine_failure_keeps_bytes() {
    let root = temp_root("qfail-workbench");
    let file = root.join("workbench.json");
    fs::write(&file, "[]").unwrap();
    fs::write(root.join("quarantine"), "blocker").unwrap();
    let dir = root.to_str().unwrap();
    assert_eq!(Store::new(dir, &json!({})).err().unwrap(), "LOCAL_STORAGE_INVALID");
    assert_eq!(fs::read_to_string(&file).unwrap(), "[]");
    assert!(!root.join("statistics.json").exists(), "no legacy ledger write after a failed quarantine");
    assert!(!root.join("statistics.db").exists(), "no SQLite ledger write after a failed quarantine");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn labels_transient_read_failure_refuses_write_and_recovers() {
    let root = temp_root("labels-io");
    let obstacle = root.join(FILE);
    fs::create_dir(&obstacle).unwrap();
    let mut labels = SessionLabels::open(&root);
    assert!(labels.all().is_empty());
    let patch = json!({"alias": "renamed"});
    assert!(matches!(labels.set(&key('a'), &patch), Err(LabelError::Storage(_))));
    assert!(obstacle.is_dir(), "a refused write must not touch the obstacle");

    // The transient failure clears and the original file becomes readable again.
    fs::remove_dir(&obstacle).unwrap();
    let original = json!({"schemaVersion": "SessionLabelsV1", "labels": {key('b'): {"alias": "original"}}});
    fs::write(&obstacle, serde_json::to_string(&original).unwrap()).unwrap();
    let saved = labels.set(&key('a'), &patch).unwrap();
    assert_eq!(saved.get(&key('b')).and_then(|v| v["alias"].as_str()), Some("original"), "the recovered original labels must survive");
    assert_eq!(saved.get(&key('a')).and_then(|v| v["alias"].as_str()), Some("renamed"));
    let on_disk: Value = serde_json::from_slice(&fs::read(&obstacle).unwrap()).unwrap();
    assert_eq!(on_disk["labels"][&key('b')]["alias"], "original");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn labels_getter_surfaces_transient_failure_and_recovers() {
    let root = temp_root("labels-getter");
    let obstacle = root.join(FILE);
    fs::create_dir(&obstacle).unwrap();
    let mut labels = SessionLabels::open(&root);
    assert!(matches!(labels.ensure_readable(), Err(LabelError::Storage(_))));
    fs::remove_dir(&obstacle).unwrap();
    let original = json!({"schemaVersion": "SessionLabelsV1", "labels": {key('b'): {"turn": 4}}});
    fs::write(&obstacle, serde_json::to_string(&original).unwrap()).unwrap();
    labels.ensure_readable().unwrap();
    assert_eq!(labels.all().get(&key('b')).and_then(|v| v["turn"].as_u64()), Some(4));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn labels_malformed_file_stays_empty_and_writable() {
    let root = temp_root("labels-bad");
    let file = root.join(FILE);
    fs::write(&file, "{bad").unwrap();
    let mut labels = SessionLabels::open(&root);
    assert!(labels.all().is_empty());
    labels.ensure_readable().unwrap();
    let saved = labels.set(&key('a'), &json!({"pinned": true})).unwrap();
    assert_eq!(saved.get(&key('a')).and_then(|v| v["pinned"].as_bool()), Some(true));
    fs::remove_dir_all(&root).unwrap();
}