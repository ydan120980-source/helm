use crate::js_json::{stringify, write_statistics};
use crate::statistics_io::{read_statistics, DEFAULT_CHUNK_SIZE, DEFAULT_THRESHOLD};
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Recovery {
    pub file: String,
    pub quarantined: Option<String>,
    pub code: String,
}

pub fn atomic(file: &Path, value: &Value, ledger: bool) -> std::io::Result<()> {
    if !ledger {
        return crate::fs_safe::write_bytes_atomic(file, stringify(value).as_bytes());
    }
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let suffix: String = rand::random::<[u8; 6]>().iter().map(|b| format!("{b:02x}")).collect();
    let mut temporary = file.as_os_str().to_os_string();
    temporary.push(format!(".tmp-{suffix}"));
    let temporary = PathBuf::from(temporary);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut handle = options.open(&temporary)?;

    let result = (|| -> std::io::Result<()> {
        let mut failure: Option<std::io::Error> = None;
        write_statistics(value, &mut |text| {
            if failure.is_none() {
                if let Err(e) = handle.write_all(text.as_bytes()) {
                    failure = Some(e);
                }
            }
        });
        if let Some(e) = failure {
            return Err(e);
        }
        handle.sync_all()?;
        drop(handle);
        fs::rename(&temporary, file)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

pub fn quarantine_file(file: &Path, code: &str) -> Recovery {
    let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let directory = file.parent().unwrap_or(Path::new(".")).join("quarantine");
    let stamp = crate::time::iso_from_ms(crate::time::now_ms()).replace(':', "-");
    let (stem, ext) = match name.strip_suffix(".json") {
        Some(stem) => (stem, ".json"),
        None => (name.as_str(), ""),
    };
    let target = directory.join(format!("{stem}-{stamp}{ext}"));
    let base = Recovery { file: name.clone(), quarantined: None, code: code.to_string() };
    if fs::create_dir_all(&directory).is_err() {
        return Recovery { code: if code == "INVALID_JSON" { "QUARANTINE_FAILED".to_string() } else { base.code }, ..base };
    }
    match fs::rename(file, &target) {
        Ok(()) => Recovery {
            quarantined: Some(format!("quarantine/{}", target.file_name().unwrap().to_string_lossy())),
            ..base
        },
        Err(_) => Recovery { code: if code == "INVALID_JSON" { "QUARANTINE_FAILED".to_string() } else { base.code }, ..base },
    }
}

pub fn load(file: &Path, fallback: Value, recovered: Option<&mut Vec<Recovery>>, ledger: bool) -> Result<Value, String> {
    let parsed = if ledger {
        read_statistics(file, DEFAULT_CHUNK_SIZE, DEFAULT_THRESHOLD)
    } else {
        fs::read_to_string(file)
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => "ENOENT".to_string(),
                _ => format!("EIO:{}", e.raw_os_error().map(|c| c.to_string()).unwrap_or_default()),
            })
            .and_then(|text| serde_json::from_str(&text).map_err(|_| "INVALID_JSON".to_string()))
    };
    match parsed {
        Ok(value) => Ok(value),
        Err(code) if code == "ENOENT" => Ok(fallback),
        // Only content that is actually corrupt may be quarantined. A transient
        // I/O failure keeps the file untouched and reports an error instead.
        Err(code) if code == "INVALID_JSON" || code == "INVALID_SAVED_JSON" => match recovered {
            Some(list) => {
                let recovery = quarantine_file(file, "INVALID_JSON");
                let quarantined = recovery.quarantined.is_some();
                list.push(recovery);
                if quarantined {
                    Ok(fallback)
                } else {
                    Err("LOCAL_STORAGE_INVALID".to_string())
                }
            }
            None => Err("LOCAL_STORAGE_INVALID".to_string()),
        },
        Err(_) => Err("LOCAL_STORAGE_INVALID".to_string()),
    }
}