// SQLite opens only a private snapshot. The source database and WAL are
// copied through read-only file handles, leaving the source SHM untouched.
use crate::policy::{mtime_ms, Audit};
use crate::time::now_ms;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Map, Value};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Cursor, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

const MAX_FILE: u64 = 512 * 1024 * 1024;
const HEADER: u64 = 32;
const FRAME_HEADER: u64 = 24;
const SNAPSHOT_PREFIX: &str = "quotadock-sqlite-";
const LEASES_DIR: &str = "quotadock-db-leases-v1";
const OWNER_MARKER: &str = "quotadock.owner.json";
const OWNER_TAG: &str = "quotadock-sqlite-snapshot-v1";
const DROP_RETRY_DELAYS_MS: &[u64] = &[5, 10, 20, 40, 80, 120, 160];

pub fn checksum(bytes: &[u8], initial: [u32; 2], little: bool) -> [u32; 2] {
    let [mut s1, mut s2] = initial;
    let read = |at: usize| -> u32 {
        let b = [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
        if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };
    let mut i = 0;
    while i + 8 <= bytes.len() {
        let a = read(i);
        let b = read(i + 4);
        s1 = s1.wrapping_add(a).wrapping_add(s2);
        s2 = s2.wrapping_add(b).wrapping_add(s1);
        i += 8;
    }
    [s1, s2]
}

fn be32(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

struct Commit {
    page_size: usize,
    pages: u32,
    end: u64,
}

impl Commit {
    fn size(&self) -> u64 {
        self.pages as u64 * self.page_size as u64
    }
}

fn snapshot_error(_: io::Error) -> String {
    "SOURCE_PARSE_FAILED".to_owned()
}

fn committed_wal(wal: &mut impl Read, len: u64) -> Result<Option<Commit>, String> {
    if len == 0 {
        return Ok(None);
    }
    let mut header = [0; HEADER as usize];
    if len < HEADER {
        return Err("WAL_HEADER_INVALID".to_owned());
    }
    wal.read_exact(&mut header).map_err(snapshot_error)?;
    let magic = be32(&header, 0);
    if ![0x377f0682u32, 0x377f0683].contains(&magic) {
        return Err("WAL_HEADER_INVALID".to_string());
    }
    let size = be32(&header, 8) as usize;
    let little = magic == 0x377f0682;
    if !(512..=65_536).contains(&size) || !size.is_power_of_two() {
        return Err("WAL_PAGE_INVALID".to_string());
    }
    let mut sum = checksum(&header[..24], [0, 0], little);
    if sum[0] != be32(&header, 24) || sum[1] != be32(&header, 28) {
        return Err("WAL_CHECKSUM_INVALID".to_string());
    }
    let mut committed = None;
    let mut at = HEADER;
    let mut frame = [0; FRAME_HEADER as usize];
    let mut payload = vec![0; size];
    while at + FRAME_HEADER + size as u64 <= len {
        wal.read_exact(&mut frame).map_err(snapshot_error)?;
        wal.read_exact(&mut payload).map_err(snapshot_error)?;
        if frame[8..16] != header[16..24] {
            break;
        }
        sum = checksum(&frame[..8], sum, little);
        sum = checksum(&payload, sum, little);
        if sum[0] != be32(&frame, 16) || sum[1] != be32(&frame, 20) {
            break;
        }
        let page = be32(&frame, 0);
        if page == 0 || page as u64 * size as u64 > MAX_FILE {
            return Err("WAL_SIZE_LIMIT".to_string());
        }
        at += FRAME_HEADER + size as u64;
        let pages = be32(&frame, 4);
        if pages != 0 {
            committed = Some(Commit {
                page_size: size,
                pages,
                end: at,
            });
        }
    }
    if committed
        .as_ref()
        .is_some_and(|commit| commit.size() > MAX_FILE)
    {
        return Err("WAL_SIZE_LIMIT".to_string());
    }
    Ok(committed)
}

fn apply_commit(
    wal: &mut (impl Read + Seek),
    image: &mut (impl Write + Seek),
    commit: &Commit,
) -> io::Result<()> {
    wal.seek(SeekFrom::Start(HEADER))?;
    let mut at = HEADER;
    let mut frame = [0; FRAME_HEADER as usize];
    let mut payload = vec![0; commit.page_size];
    while at < commit.end {
        wal.read_exact(&mut frame)?;
        wal.read_exact(&mut payload)?;
        let page = be32(&frame, 0);
        if page <= commit.pages {
            image.seek(SeekFrom::Start((page as u64 - 1) * commit.page_size as u64))?;
            image.write_all(&payload)?;
        }
        at += FRAME_HEADER + commit.page_size as u64;
    }
    Ok(())
}

pub fn overlay_wal(main: &[u8], wal: Option<&[u8]>) -> Result<Vec<u8>, String> {
    overlay_wal_bounded(main, wal, MAX_FILE)
}

fn overlay_wal_bounded(main: &[u8], wal: Option<&[u8]>, max_bytes: u64) -> Result<Vec<u8>, String> {
    let wal = wal.unwrap_or_default();
    let mut reader = Cursor::new(wal);
    let Some(commit) = committed_wal(&mut reader, wal.len() as u64)? else {
        return Ok(main.to_vec());
    };
    if commit.size() > max_bytes {
        return Err("WAL_IN_MEMORY_LIMIT".to_owned());
    }
    let mut image = vec![0; commit.size() as usize];
    let copy = image.len().min(main.len());
    image[..copy].copy_from_slice(&main[..copy]);
    apply_commit(&mut reader, &mut Cursor::new(image.as_mut_slice()), &commit)
        .map_err(snapshot_error)?;
    Ok(image)
}

pub fn open_image(image: &[u8]) -> Result<Connection, String> {
    let mut db =
        Connection::open_in_memory().map_err(|_| "DATABASE_FORMAT_UNSUPPORTED".to_string())?;
    // SAFETY: The allocation and copy use the same checked byte length.
    // Patch WAL header bytes (18/19 = 1) directly in SQLite's owned buffer so we avoid
    // cloning the entire multi-megabyte database image twice.
    unsafe {
        let ptr = rusqlite::ffi::sqlite3_malloc64(image.len() as u64) as *mut u8;
        let ptr =
            std::ptr::NonNull::new(ptr).ok_or_else(|| "DATABASE_FORMAT_UNSUPPORTED".to_string())?;
        if !image.is_empty() {
            std::ptr::copy_nonoverlapping(image.as_ptr(), ptr.as_ptr(), image.len());
        }
        if image.len() >= 20 {
            *ptr.as_ptr().add(18) = 1;
            *ptr.as_ptr().add(19) = 1;
        }
        let data = rusqlite::serialize::OwnedData::from_raw_nonnull(ptr, image.len());
        db.deserialize(rusqlite::DatabaseName::Main, data, true)
            .map_err(|_| "DATABASE_FORMAT_UNSUPPORTED".to_string())?;
    }
    Ok(db)
}

// sql.js row shape: column name -> value. BLOBs stay byte arrays internally
// (only Antigravity's gen_metadata reads them, converting back to bytes).
pub fn query(db: &Connection, sql: &str) -> Result<Vec<Map<String, Value>>, String> {
    let mut statement = db.prepare(sql).map_err(|e| format!("SQL_ERROR:{e}"))?;
    let columns: Vec<String> = statement
        .column_names()
        .iter()
        .map(|c| c.to_string())
        .collect();
    let mut rows = statement.query([]).map_err(|e| format!("SQL_ERROR:{e}"))?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().map_err(|e| format!("SQL_ERROR:{e}"))? {
        let mut map = Map::new();
        for (i, column) in columns.iter().enumerate() {
            let value = match row.get_ref(i).map_err(|e| format!("SQL_ERROR:{e}"))? {
                rusqlite::types::ValueRef::Null => Value::Null,
                rusqlite::types::ValueRef::Integer(n) => serde_json::json!(n),
                rusqlite::types::ValueRef::Real(f) => serde_json::json!(f),
                rusqlite::types::ValueRef::Text(t) => {
                    Value::String(String::from_utf8_lossy(t).to_string())
                }
                rusqlite::types::ValueRef::Blob(b) => {
                    Value::Array(b.iter().map(|byte| serde_json::json!(byte)).collect())
                }
            };
            map.insert(column.clone(), value);
        }
        out.push(map);
    }
    Ok(out)
}

#[cfg(windows)]
fn try_lock_exclusive(file: &File) -> io::Result<bool> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::ERROR_LOCK_VIOLATION;
    use windows_sys::Win32::Storage::FileSystem::{
        LockFileEx, LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY,
    };
    use windows_sys::Win32::System::IO::OVERLAPPED;

    // SAFETY: `file.as_raw_handle()` is a valid open file handle for the duration of the call,
    // and `overlapped` is a zeroed stack struct used synchronously with `LOCKFILE_FAIL_IMMEDIATELY`.
    let ok = unsafe {
        let mut overlapped: OVERLAPPED = std::mem::zeroed();
        LockFileEx(
            file.as_raw_handle(),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut overlapped,
        )
    };
    if ok != 0 {
        Ok(true)
    } else {
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(ERROR_LOCK_VIOLATION as i32) {
            Ok(false)
        } else {
            Err(err)
        }
    }
}

#[cfg(not(windows))]
fn try_lock_exclusive(_file: &File) -> io::Result<bool> {
    Ok(true)
}

pub fn lock_lease_for_test(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    if !try_lock_exclusive(&file)? {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "lease already locked",
        ));
    }
    Ok(file)
}

fn valid_hex_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn verify_owner_marker(dir: &Path, expected_id: &str) -> bool {
    let marker = dir.join(OWNER_MARKER);
    let Ok(meta) = fs::symlink_metadata(&marker) else {
        return false;
    };
    if !meta.is_file() || reparse(&meta) || meta.len() > 4096 {
        return false;
    }
    let Ok(bytes) = fs::read(&marker) else {
        return false;
    };
    let Ok(val) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    val["owner"].as_str() == Some(OWNER_TAG) && val["id"].as_str() == Some(expected_id)
}

fn remove_snapshot_dir(root: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(root) else {
        return true;
    };
    if !meta.is_dir() || reparse(&meta) {
        return false;
    }
    for name in ["snapshot.sqlite", "frames.bin", OWNER_MARKER] {
        let path = root.join(name);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return false,
        }
    }
    match fs::remove_dir(root) {
        Ok(()) => true,
        Err(err) if err.kind() == io::ErrorKind::NotFound => true,
        Err(_) => false,
    }
}

pub fn sweep_snapshots() -> usize {
    sweep_snapshots_in(&std::env::temp_dir())
}

pub fn sweep_snapshots_in(temp_root: &Path) -> usize {
    let Ok(entries) = fs::read_dir(temp_root) else {
        return 0;
    };
    let leases_dir = temp_root.join(LEASES_DIR);
    let mut cleaned = 0;
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let Some(id) = name.strip_prefix(SNAPSHOT_PREFIX) else {
            continue;
        };
        if !valid_hex_id(id) {
            continue;
        }
        let dir_path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&dir_path) else {
            continue;
        };
        if !meta.is_dir() || reparse(&meta) {
            continue;
        }
        if !verify_owner_marker(&dir_path, id) {
            continue;
        }
        let lease_path = leases_dir.join(format!("{id}.lease"));
        let lease_lock = if lease_path.exists() {
            match OpenOptions::new().read(true).write(true).open(&lease_path) {
                Ok(file) => match try_lock_exclusive(&file) {
                    Ok(true) => Some(file),
                    _ => continue,
                },
                Err(err) if err.kind() == io::ErrorKind::NotFound => None,
                Err(_) => continue,
            }
        } else {
            None
        };
        if remove_snapshot_dir(&dir_path) {
            drop(lease_lock);
            let _ = fs::remove_file(&lease_path);
            cleaned += 1;
        }
    }
    cleaned
}

struct Snapshot {
    root: PathBuf,
    lease_path: PathBuf,
    lease_file: Option<File>,
}

impl Snapshot {
    fn create_in(temp_root: &Path) -> io::Result<Self> {
        let random: [u8; 16] = rand::random();
        let id: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let root = temp_root.join(format!("{SNAPSHOT_PREFIX}{id}"));
        let leases_dir = temp_root.join(LEASES_DIR);
        fs::create_dir_all(&leases_dir)?;
        let lease_path = leases_dir.join(format!("{id}.lease"));
        let mut lease_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&lease_path)?;
        let _ = try_lock_exclusive(&lease_file);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            if let Err(err) = fs::DirBuilder::new().mode(0o700).create(&root) {
                drop(lease_file);
                let _ = fs::remove_file(&lease_path);
                return Err(err);
            }
        }
        #[cfg(not(unix))]
        if let Err(err) = fs::create_dir(&root) {
            drop(lease_file);
            let _ = fs::remove_file(&lease_path);
            return Err(err);
        }
        let meta = json!({
            "owner": OWNER_TAG,
            "id": id,
            "pid": std::process::id(),
            "createdAtMs": now_ms(),
        })
        .to_string();
        let _ = lease_file.write_all(meta.as_bytes());
        if let Err(err) = fs::write(root.join(OWNER_MARKER), meta.as_bytes()) {
            let _ = fs::remove_dir(&root);
            drop(lease_file);
            let _ = fs::remove_file(&lease_path);
            return Err(err);
        }
        Ok(Self {
            root,
            lease_path,
            lease_file: Some(lease_file),
        })
    }

    fn file(&self, name: &str) -> io::Result<File> {
        OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(self.root.join(name))
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        let mut removed = remove_snapshot_dir(&self.root);
        if !removed {
            for delay_ms in DROP_RETRY_DELAYS_MS {
                thread::sleep(Duration::from_millis(*delay_ms));
                if remove_snapshot_dir(&self.root) {
                    removed = true;
                    break;
                }
            }
        }
        self.lease_file.take();
        if removed {
            let _ = fs::remove_file(&self.lease_path);
        }
    }
}

fn reparse(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.file_type().is_symlink()
}

fn unchanged(before: &Metadata, after: &Metadata) -> bool {
    before.len() == after.len() && mtime_ms(before) == mtime_ms(after)
}

fn source_error(_: io::Error) -> String {
    "SOURCE_SIZE_OR_LINK".to_owned()
}

fn copy_source(file: &Path, destination: &mut impl Write, audit: &mut Audit) -> Result<u64, String> {
    let stat = fs::symlink_metadata(file).map_err(source_error)?;
    if !stat.is_file() || reparse(&stat) || stat.len() > MAX_FILE {
        return Err("SOURCE_SIZE_OR_LINK".to_owned());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut source = options.open(file).map_err(source_error)?;
    let opened = source.metadata().map_err(source_error)?;
    if !opened.is_file() || reparse(&opened) {
        return Err("SOURCE_SIZE_OR_LINK".to_owned());
    }
    if !unchanged(&stat, &opened) {
        return Err("SOURCE_BUSY".to_owned());
    }
    audit.reads += 1;
    let copied = io::copy(
        &mut Read::by_ref(&mut source).take(stat.len() + 1),
        destination,
    )
    .map_err(source_error)?;
    if copied != stat.len() || !unchanged(&stat, &source.metadata().map_err(source_error)?) {
        return Err("SOURCE_BUSY".to_owned());
    }
    Ok(copied)
}

fn wal_metadata(path: &str, missing_or_denied: &str) -> Result<Option<Metadata>, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.is_file() || reparse(&meta) || meta.len() > MAX_FILE {
                return Err("SOURCE_SIZE_OR_LINK".to_owned());
            }
            Ok(Some(meta))
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(missing_or_denied.to_owned()),
    }
}

const IN_MEMORY_DB_MAX_BYTES: u64 = 32 * 1024 * 1024;

fn read_database_in_memory<T>(
    file: &str,
    before: &Metadata,
    wal_path: &str,
    wal_before: Option<&Metadata>,
    audit: &mut Audit,
    visit: &mut dyn FnMut(&Connection) -> Result<T, String>,
) -> Result<T, String> {
    let mut main_bytes = Vec::with_capacity(before.len() as usize);
    let len = copy_source(Path::new(file), &mut main_bytes, audit)?;
    if len < 16 || &main_bytes[..16] != b"SQLite format 3\0" {
        return Err("DATABASE_FORMAT_UNSUPPORTED".to_string());
    }
    let wal_bytes = match wal_before {
        Some(wm) => {
            let mut buf = Vec::with_capacity(wm.len() as usize);
            copy_source(Path::new(wal_path), &mut buf, audit)?;
            Some(buf)
        }
        None => None,
    };
    let after = fs::metadata(file).map_err(|_| "SOURCE_BUSY".to_string())?;
    let wal_after = wal_metadata(wal_path, "SOURCE_BUSY")?;
    if !unchanged(before, &after)
        || wal_before.is_some() != wal_after.is_some()
        || match (wal_before, &wal_after) {
            (Some(b), Some(a)) => !unchanged(b, a),
            _ => false,
        }
    {
        return Err("SOURCE_BUSY".to_string());
    }
    let image = if let Some(wal) = wal_bytes {
        let overlaid = overlay_wal_bounded(&main_bytes, Some(&wal), IN_MEMORY_DB_MAX_BYTES)?;
        drop(main_bytes);
        drop(wal);
        overlaid
    } else {
        main_bytes
    };
    let db = open_image(&image)?;
    drop(image);
    let _ = db.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true);
    db.execute_batch(
        "PRAGMA cache_size=-2048; PRAGMA mmap_size=0; PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA cell_size_check=ON;",
    )
    .map_err(|_| "DATABASE_FORMAT_UNSUPPORTED".to_owned())?;
    visit(&db)
}

pub fn read_database<T>(
    file: &str,
    audit: &mut Audit,
    visit: &mut dyn FnMut(&Connection) -> Result<T, String>,
) -> Result<T, String> {
    if let Ok(before) = fs::symlink_metadata(file) {
        if before.is_file() && !reparse(&before) && before.len() <= IN_MEMORY_DB_MAX_BYTES {
            let wal_path = format!("{file}-wal");
            if let Ok(wal_before) = wal_metadata(&wal_path, "SOURCE_UNREADABLE") {
                let total = before
                    .len()
                    .saturating_add(wal_before.as_ref().map_or(0, Metadata::len));
                if total <= IN_MEMORY_DB_MAX_BYTES {
                    match read_database_in_memory(
                        file,
                        &before,
                        &wal_path,
                        wal_before.as_ref(),
                        audit,
                        visit,
                    ) {
                        Ok(value) => return Ok(value),
                        Err(ref err) if err == "WAL_IN_MEMORY_LIMIT" => {}
                        Err(err) => return Err(err),
                    }
                }
            }
        }
    }
    read_database_in(&std::env::temp_dir(), file, audit, &mut |db, _| visit(db))
}

pub fn read_database_in<T>(
    temp_root: &Path,
    file: &str,
    audit: &mut Audit,
    visit: &mut dyn FnMut(&Connection, &Path) -> Result<T, String>,
) -> Result<T, String> {
    let before = fs::metadata(file).map_err(|_| "SOURCE_PARSE_FAILED".to_string())?;
    let wal_path = format!("{file}-wal");
    let wal_before = wal_metadata(&wal_path, "SOURCE_UNREADABLE")?;
    let snapshot = Snapshot::create_in(temp_root).map_err(snapshot_error)?;
    let mut image = snapshot.file("snapshot.sqlite").map_err(snapshot_error)?;
    let len = copy_source(Path::new(file), &mut image, audit)?;
    let mut header = [0; 16];
    image.rewind().map_err(snapshot_error)?;
    if len < 16 || image.read_exact(&mut header).is_err() || &header != b"SQLite format 3\0" {
        return Err("DATABASE_FORMAT_UNSUPPORTED".to_string());
    }
    let wal = match &wal_before {
        Some(_) => {
            let mut wal = snapshot.file("frames.bin").map_err(snapshot_error)?;
            let len = copy_source(Path::new(&wal_path), &mut wal, audit)?;
            wal.rewind().map_err(snapshot_error)?;
            Some((wal, len))
        }
        None => None,
    };
    let after = fs::metadata(file).map_err(|_| "SOURCE_BUSY".to_string())?;
    let wal_after = wal_metadata(&wal_path, "SOURCE_BUSY")?;
    if !unchanged(&before, &after)
        || wal_before.is_some() != wal_after.is_some()
        || match (&wal_before, &wal_after) {
            (Some(b), Some(a)) => !unchanged(b, a),
            _ => false,
        }
    {
        return Err("SOURCE_BUSY".to_string());
    }
    if let Some((mut wal, len)) = wal {
        if let Some(commit) = committed_wal(&mut wal, len)? {
            image.set_len(commit.size()).map_err(snapshot_error)?;
            apply_commit(&mut wal, &mut image, &commit).map_err(snapshot_error)?;
        }
        drop(wal);
    }
    if image.metadata().map_err(snapshot_error)?.len() >= 20 {
        // Only the isolated copy uses a rollback-mode header. It contains all
        // committed pages and has no associated WAL or SHM.
        image.seek(SeekFrom::Start(18)).map_err(snapshot_error)?;
        image.write_all(&[1, 1]).map_err(snapshot_error)?;
    }
    drop(image);
    let db = Connection::open_with_flags(
        snapshot.root.join("snapshot.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| "DATABASE_FORMAT_UNSUPPORTED".to_owned())?;
    let _ = db.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true);
    db.execute_batch(
        "PRAGMA mmap_size=0; PRAGMA cache_size=-2048; PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA cell_size_check=ON;",
    )
    .map_err(|_| "DATABASE_FORMAT_UNSUPPORTED".to_owned())?;
    visit(&db, &snapshot.root)
}

pub fn read_item_table_value(
    file: &str,
    audit: &mut Audit,
    key: &str,
) -> Result<Option<Vec<u8>>, String> {
    read_database(file, audit, &mut |db| {
        let mut stmt = db
            .prepare_cached("SELECT value FROM ItemTable WHERE key = ?1 LIMIT 1")
            .map_err(|_| "DATABASE_FORMAT_UNSUPPORTED".to_owned())?;
        let mut rows = stmt
            .query([key])
            .map_err(|_| "DATABASE_FORMAT_UNSUPPORTED".to_owned())?;
        let Some(row) = rows
            .next()
            .map_err(|_| "DATABASE_FORMAT_UNSUPPORTED".to_owned())?
        else {
            return Ok(None);
        };
        match row
            .get_ref(0)
            .map_err(|_| "DATABASE_FORMAT_UNSUPPORTED".to_owned())?
        {
            rusqlite::types::ValueRef::Text(bytes) | rusqlite::types::ValueRef::Blob(bytes) => {
                Ok(Some(bytes.to_vec()))
            }
            _ => Ok(None),
        }
    })
}

#[cfg(test)]
mod item_table_tests {
    use super::*;

    #[test]
    fn reads_item_table_text_and_blob_without_locking_source() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("state.vscdb");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB);
                 INSERT INTO ItemTable (key, value) VALUES ('cursorAuth/accessToken', 'synthetic-token');",
            )
            .unwrap();
        }
        let mut audit = Audit::new();
        let path_str = db_path.to_str().unwrap();
        let val = read_item_table_value(path_str, &mut audit, "cursorAuth/accessToken").unwrap();
        assert_eq!(val.as_deref(), Some(b"synthetic-token".as_slice()));
        let missing = read_item_table_value(path_str, &mut audit, "cursorAuth/other").unwrap();
        assert!(missing.is_none());
        assert_eq!(audit.reads, 2);
    }
}
