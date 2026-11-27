use rusqlite::Connection;
use std::fs::{self, OpenOptions};
use std::path::Path;
use std::thread;
use std::time::Duration;
use usage_engine::policy::Audit;
use usage_engine::sqlite_memory::{read_database, sweep_snapshots_in};

fn create_sqlite_db(path: &Path) {
    let conn = Connection::open(path).expect("open sqlite db");
    conn.execute_batch(
        "PRAGMA journal_mode=DELETE;
         CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT);
         INSERT INTO items (id, name) VALUES (1, 'alpha');",
    )
    .expect("init sqlite db");
}

#[test]
fn wal_directory_obstacle_fails_loudly_without_touching_shm() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("source.sqlite");
    create_sqlite_db(&db_path);

    // Place a directory at `<db>-wal` so WAL metadata exists as a non-file obstacle.
    let wal_dir = dir.path().join("source.sqlite-wal");
    fs::create_dir(&wal_dir).expect("create wal obstacle dir");

    let shm_path = dir.path().join("source.sqlite-shm");
    assert!(!shm_path.exists());

    let mut audit = Audit::new();
    let result = read_database(
        db_path.to_str().expect("db path str"),
        &mut audit,
        &mut |conn| {
            let count: i64 = conn
                .query_row("SELECT COUNT(*) FROM items", [], |row| row.get(0))
                .map_err(|e| e.to_string())?;
            Ok(count)
        },
    );

    assert_eq!(result, Err("SOURCE_SIZE_OR_LINK".to_string()));
    assert!(!shm_path.exists(), "source -shm must never be created or touched");
}

#[test]
fn snapshot_drop_retries_transient_handle_hold_and_cleans_up_in_custom_temp() {
    let temp_root = tempfile::tempdir().expect("temp root");
    let source_dir = tempfile::tempdir().expect("source dir");
    let db_path = source_dir.path().join("state.vscdb");
    create_sqlite_db(&db_path);

    let mut audit = Audit::new();
    let snapshot_dir_seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let snapshot_dir_clone = snapshot_dir_seen.clone();

    let count = usage_engine::sqlite_memory::read_database_in(
        temp_root.path(),
        db_path.to_str().expect("db path str"),
        &mut audit,
        &mut |conn, snap_root| {
            *snapshot_dir_clone.lock().expect("lock") = Some(snap_root.to_path_buf());
            let target = snap_root.join("snapshot.sqlite");
            // Hold a non-delete-sharing handle briefly across the end of `visit`
            // so `Snapshot::drop` encounters a transient EPERM/sharing violation on first unlink.
            #[cfg(windows)]
            let held = {
                use std::os::windows::fs::OpenOptionsExt;
                OpenOptions::new()
                    .read(true)
                    .share_mode(0x0000_0001 | 0x0000_0002) // FILE_SHARE_READ | FILE_SHARE_WRITE (no FILE_SHARE_DELETE)
                    .open(&target)
                    .expect("hold transient handle")
            };
            #[cfg(not(windows))]
            let held = File::open(&target).expect("hold handle");

            thread::spawn(move || {
                thread::sleep(Duration::from_millis(80));
                drop(held);
            });

            let count: i64 = conn
                .query_row("SELECT COUNT(*) FROM items", [], |row| row.get(0))
                .map_err(|e| e.to_string())?;
            Ok(count)
        },
    )
    .expect("read_database_in succeeds");

    assert_eq!(count, 1);
    let snap_root = snapshot_dir_seen
        .lock()
        .expect("lock")
        .clone()
        .expect("snap_root recorded");
    assert!(
        !snap_root.exists(),
        "snapshot root should be deleted after bounded retry in Drop"
    );
    let remaining: Vec<_> = fs::read_dir(temp_root.path())
        .expect("read temp_root")
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.starts_with("quotadock-sqlite-"))
        })
        .collect();
    assert!(
        remaining.is_empty(),
        "no quotadock-sqlite-* directories may remain"
    );
}

#[test]
fn startup_sweep_removes_orphaned_snapshots_and_preserves_active_or_foreign_dirs() {
    let temp_root = tempfile::tempdir().expect("temp root");
    let leases_dir = temp_root.path().join("quotadock-db-leases-v1");
    fs::create_dir_all(&leases_dir).expect("create leases dir");

    // 1. Orphaned snapshot with an unlocked lease file and owner marker
    let orphan_id = "00112233445566778899aabbccddeeff";
    let orphan_dir = temp_root
        .path()
        .join(format!("quotadock-sqlite-{orphan_id}"));
    fs::create_dir_all(&orphan_dir).expect("create orphan dir");
    fs::write(
        orphan_dir.join("quotadock.owner.json"),
        r#"{"owner":"quotadock-sqlite-snapshot-v1","id":"00112233445566778899aabbccddeeff"}"#,
    )
    .expect("write owner marker");
    fs::write(orphan_dir.join("snapshot.sqlite"), b"dummy").expect("write dummy");
    let orphan_lease = leases_dir.join(format!("{orphan_id}.lease"));
    fs::write(&orphan_lease, b"orphan").expect("write orphan lease");

    // 2. Active snapshot whose lease file is currently locked exclusively
    let active_id = "ffeeddccbbaa99887766554433221100";
    let active_dir = temp_root
        .path()
        .join(format!("quotadock-sqlite-{active_id}"));
    fs::create_dir_all(&active_dir).expect("create active dir");
    fs::write(
        active_dir.join("quotadock.owner.json"),
        r#"{"owner":"quotadock-sqlite-snapshot-v1","id":"ffeeddccbbaa99887766554433221100"}"#,
    )
    .expect("write active owner");
    let active_lease_path = leases_dir.join(format!("{active_id}.lease"));
    let _active_lease_lock = usage_engine::sqlite_memory::lock_lease_for_test(&active_lease_path)
        .expect("lock active lease");

    // 3. Foreign directory matching prefix but without valid owner marker
    let foreign_dir = temp_root
        .path()
        .join("quotadock-sqlite-foreign-unowned");
    fs::create_dir_all(&foreign_dir).expect("create foreign dir");
    fs::write(foreign_dir.join("notes.txt"), b"keep me").expect("write foreign file");

    let cleaned = sweep_snapshots_in(temp_root.path());
    assert_eq!(cleaned, 1, "exactly the unlocked orphan snapshot should be swept");
    assert!(!orphan_dir.exists(), "orphan snapshot dir must be removed");
    assert!(!orphan_lease.exists(), "orphan lease file must be removed");
    assert!(active_dir.exists(), "active locked snapshot dir must be preserved");
    assert!(foreign_dir.exists(), "unowned directory without marker must be preserved");
}
