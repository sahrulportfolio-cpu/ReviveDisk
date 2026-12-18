//! ReviveDisk Recovery Vault — Lightweight Proactive File Protection Service.
//!
//! Monitors user-chosen folders in the background and keeps content-addressed,
//! gzip-compressed, SHA-256-verified snapshots of important files before they
//! are deleted (even on TRIM-enabled SSDs). When a protected file disappears
//! from disk, it remains immediately recoverable bit-for-bit from the Vault.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{RecoveryError, Result};

const IGNORED_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    "target",
    "__pycache__",
    ".venv",
    "venv",
    "$recycle.bin",
    "system volume information",
    "appdata",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultConfig {
    pub enabled: bool,
    pub vault_dir: String,
    pub protected_folders: Vec<String>,
    /// Maximum total compressed storage used by the Vault (default 2 GiB).
    pub max_vault_bytes: u64,
    /// Maximum individual file size tracked by Vault (default 50 MiB).
    pub max_file_bytes: u64,
}

impl Default for VaultConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            vault_dir: default_vault_dir().display().to_string(),
            protected_folders: Vec::new(),
            max_vault_bytes: 2 * 1024 * 1024 * 1024,
            max_file_bytes: 50 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultEntry {
    pub id: u64,
    pub original_path: String,
    pub file_name: String,
    pub size: u64,
    pub compressed_size: u64,
    pub sha256: String,
    pub modified_unix: i64,
    pub backed_up_unix: i64,
    pub deleted_unix: Option<i64>,
    pub is_deleted_on_disk: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultStatus {
    pub config: VaultConfig,
    pub watcher_running: bool,
    pub total_entries: usize,
    pub deleted_entries: usize,
    pub vault_used_bytes: u64,
    pub last_sync_unix: Option<i64>,
    pub entries: Vec<VaultEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultRestoreResult {
    pub entry_id: u64,
    pub output_path: String,
    pub bytes_written: u64,
    pub sha256: String,
    pub verified: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct VaultCatalog {
    next_id: u64,
    last_sync_unix: Option<i64>,
    entries: Vec<VaultEntry>,
}

pub fn default_vault_dir() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(local).join("ReviveDisk").join("Vault");
    }
    std::env::temp_dir().join("ReviveDiskVault")
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn file_mtime_unix(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Thread-safe manager for the ReviveDisk Recovery Vault + background watcher thread.
pub struct VaultManager {
    inner: Arc<Mutex<VaultInner>>,
    watcher_active: Arc<AtomicBool>,
    stop_signal: Arc<AtomicBool>,
}

struct VaultInner {
    config: VaultConfig,
    catalog: VaultCatalog,
}

impl VaultManager {
    pub fn open_default() -> Self {
        Self::open_at(default_vault_dir())
    }

    pub fn open_at(vault_dir: PathBuf) -> Self {
        let cfg_path = vault_dir.join("vault_config.json");
        let mut config = fs::read_to_string(&cfg_path)
            .ok()
            .and_then(|s| serde_json::from_str::<VaultConfig>(&s).ok())
            .unwrap_or_else(|| VaultConfig {
                vault_dir: vault_dir.display().to_string(),
                ..VaultConfig::default()
            });
        if config.vault_dir.trim().is_empty() {
            config.vault_dir = vault_dir.display().to_string();
        }

        let cat_path = PathBuf::from(&config.vault_dir).join("vault_index.json");
        let mut catalog = fs::read_to_string(&cat_path)
            .ok()
            .and_then(|s| serde_json::from_str::<VaultCatalog>(&s).ok())
            .unwrap_or_default();
        if catalog.next_id == 0 {
            catalog.next_id = catalog.entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        }

        let mgr = Self {
            inner: Arc::new(Mutex::new(VaultInner { config, catalog })),
            watcher_active: Arc::new(AtomicBool::new(false)),
            stop_signal: Arc::new(AtomicBool::new(false)),
        };

        // Auto-start lightweight watcher if user left Vault enabled
        if mgr.inner.lock().map(|g| g.config.enabled).unwrap_or(false) {
            mgr.start_watcher();
        }

        mgr
    }

    pub fn status(&self) -> VaultStatus {
        let guard = self.inner.lock().unwrap();
        let deleted_entries = guard
            .catalog
            .entries
            .iter()
            .filter(|e| e.is_deleted_on_disk)
            .count();
        let used = compute_unique_blob_bytes(&guard.catalog.entries);
        let mut entries = guard.catalog.entries.clone();
        // Sort deleted items first, then most recently backed up
        entries.sort_by(|a, b| {
            b.is_deleted_on_disk
                .cmp(&a.is_deleted_on_disk)
                .then_with(|| b.deleted_unix.unwrap_or(0).cmp(&a.deleted_unix.unwrap_or(0)))
                .then_with(|| b.backed_up_unix.cmp(&a.backed_up_unix))
        });

        VaultStatus {
            config: guard.config.clone(),
            watcher_running: self.watcher_active.load(Ordering::Relaxed),
            total_entries: entries.len(),
            deleted_entries,
            vault_used_bytes: used,
            last_sync_unix: guard.catalog.last_sync_unix,
            entries,
        }
    }

    pub fn update_config(
        &self,
        enabled: Option<bool>,
        protected_folders: Option<Vec<String>>,
        max_vault_bytes: Option<u64>,
        max_file_bytes: Option<u64>,
    ) -> Result<VaultStatus> {
        let should_run;
        {
            let mut guard = self.inner.lock().unwrap();
            if let Some(en) = enabled {
                guard.config.enabled = en;
            }
            if let Some(folders) = protected_folders {
                let mut dedup = Vec::new();
                for f in folders {
                    let norm = f.trim().trim_end_matches(['\\', '/']).to_string();
                    if !norm.is_empty()
                        && !dedup
                            .iter()
                            .any(|x: &String| x.eq_ignore_ascii_case(&norm))
                    {
                        dedup.push(norm);
                    }
                }
                guard.config.protected_folders = dedup;
            }
            if let Some(mv) = max_vault_bytes {
                guard.config.max_vault_bytes = mv.max(64 * 1024 * 1024);
            }
            if let Some(mf) = max_file_bytes {
                guard.config.max_file_bytes = mf.max(1024 * 1024);
            }
            persist_state(&guard)?;
            should_run = guard.config.enabled;
        }

        if should_run {
            self.start_watcher();
            let _ = self.sync_now();
        } else {
            self.stop_watcher();
        }

        Ok(self.status())
    }

    pub fn add_protected_folder(&self, folder: String) -> Result<VaultStatus> {
        let norm = folder.trim().trim_end_matches(['\\', '/']).to_string();
        if norm.is_empty() || !Path::new(&norm).is_dir() {
            return Err(RecoveryError::InvalidStructure(format!(
                "Folder tidak valid atau tidak ditemukan: \"{folder}\""
            )));
        }
        let mut folders = self.inner.lock().unwrap().config.protected_folders.clone();
        if !folders.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
            folders.push(norm);
        }
        self.update_config(Some(true), Some(folders), None, None)
    }

    pub fn remove_protected_folder(&self, folder: &str) -> Result<VaultStatus> {
        let norm = folder.trim().trim_end_matches(['\\', '/']);
        let mut folders = self.inner.lock().unwrap().config.protected_folders.clone();
        folders.retain(|x| !x.eq_ignore_ascii_case(norm));
        self.update_config(None, Some(folders), None, None)
    }

    /// Runs one immediate protection sweep across all protected folders.
    pub fn sync_now(&self) -> Result<VaultStatus> {
        let mut guard = self.inner.lock().unwrap();
        sync_inner(&mut guard)?;
        Ok(VaultStatus {
            config: guard.config.clone(),
            watcher_running: self.watcher_active.load(Ordering::Relaxed),
            total_entries: guard.catalog.entries.len(),
            deleted_entries: guard
                .catalog
                .entries
                .iter()
                .filter(|e| e.is_deleted_on_disk)
                .count(),
            vault_used_bytes: compute_unique_blob_bytes(&guard.catalog.entries),
            last_sync_unix: guard.catalog.last_sync_unix,
            entries: {
                let mut e = guard.catalog.entries.clone();
                e.sort_by(|a, b| {
                    b.is_deleted_on_disk
                        .cmp(&a.is_deleted_on_disk)
                        .then_with(|| b.deleted_unix.unwrap_or(0).cmp(&a.deleted_unix.unwrap_or(0)))
                        .then_with(|| b.backed_up_unix.cmp(&a.backed_up_unix))
                });
                e
            },
        })
    }

    /// Restores a protected file from the Vault to `destination_dir` and verifies its SHA-256 bit-for-bit.
    pub fn restore_entry(&self, entry_id: u64, destination_dir: &Path) -> Result<VaultRestoreResult> {
        let (entry, vault_dir) = {
            let guard = self.inner.lock().unwrap();
            let ent = guard
                .catalog
                .entries
                .iter()
                .find(|e| e.id == entry_id)
                .cloned()
                .ok_or(RecoveryError::EntryNotFound(entry_id))?;
            (ent, PathBuf::from(&guard.config.vault_dir))
        };

        let blob_path = vault_dir.join("blobs").join(format!("{}.gz", entry.sha256));
        if !blob_path.exists() {
            return Err(RecoveryError::InvalidStructure(
                "Blob snapshot Vault untuk file ini tidak ditemukan.".into(),
            ));
        }

        fs::create_dir_all(destination_dir)?;
        let out_path = unique_output_path(destination_dir, &entry.file_name);

        let src_file = File::open(&blob_path)?;
        let mut decoder = GzDecoder::new(src_file);
        let mut dst_file = File::create(&out_path)?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        let mut written = 0u64;

        loop {
            let n = decoder.read(&mut buf)?;
            if n == 0 {
                break;
            }
            dst_file.write_all(&buf[..n])?;
            hasher.update(&buf[..n]);
            written += n as u64;
        }
        dst_file.flush()?;

        let actual_hash = hex::encode(hasher.finalize());
        let verified = actual_hash.eq_ignore_ascii_case(&entry.sha256);

        Ok(VaultRestoreResult {
            entry_id,
            output_path: out_path.display().to_string(),
            bytes_written: written,
            sha256: actual_hash,
            verified,
        })
    }

    /// Permanently removes a single entry from the Vault and garbage-collects unreferenced blobs.
    pub fn purge_entry(&self, entry_id: u64) -> Result<VaultStatus> {
        {
            let mut guard = self.inner.lock().unwrap();
            guard.catalog.entries.retain(|e| e.id != entry_id);
            gc_unused_blobs(&guard)?;
            persist_state(&guard)?;
        }
        Ok(self.status())
    }

    /// Clears all snapshots in the Vault while keeping the list of protected folders.
    pub fn clear_vault(&self) -> Result<VaultStatus> {
        {
            let mut guard = self.inner.lock().unwrap();
            guard.catalog.entries.clear();
            gc_unused_blobs(&guard)?;
            persist_state(&guard)?;
        }
        Ok(self.status())
    }

    pub fn start_watcher(&self) {
        if self.watcher_active.swap(true, Ordering::SeqCst) {
            return;
        }
        self.stop_signal.store(false, Ordering::SeqCst);
        let inner = Arc::clone(&self.inner);
        let active = Arc::clone(&self.watcher_active);
        let stop = Arc::clone(&self.stop_signal);

        std::thread::Builder::new()
            .name("revivedisk-vault-watcher".into())
            .spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    // Sleep in short increments so stop is responsive and idle CPU is ~0%
                    for _ in 0..50 {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    if let Ok(mut guard) = inner.lock() {
                        if guard.config.enabled && !guard.config.protected_folders.is_empty() {
                            let _ = sync_inner(&mut guard);
                        }
                    }
                }
                active.store(false, Ordering::SeqCst);
            })
            .ok();
    }

    pub fn stop_watcher(&self) {
        self.stop_signal.store(true, Ordering::SeqCst);
    }
}

impl Drop for VaultManager {
    fn drop(&mut self) {
        self.stop_watcher();
    }
}

fn sync_inner(inner: &mut VaultInner) -> Result<()> {
    let vault_dir = PathBuf::from(&inner.config.vault_dir);
    let blobs_dir = vault_dir.join("blobs");
    fs::create_dir_all(&blobs_dir)?;

    let now = now_unix();
    let max_file = inner.config.max_file_bytes;
    let max_vault = inner.config.max_vault_bytes;

    // Collect currently existing files in all protected folders
    let mut seen_paths: HashSet<String> = HashSet::new();
    let mut existing_by_path: HashMap<String, usize> = HashMap::new();
    for (idx, ent) in inner.catalog.entries.iter().enumerate() {
        existing_by_path.insert(ent.original_path.to_ascii_lowercase(), idx);
    }

    let folders = inner.config.protected_folders.clone();
    let mut current_used = compute_unique_blob_bytes(&inner.catalog.entries);

    for root_str in &folders {
        let root = Path::new(root_str);
        if !root.is_dir() {
            continue;
        }
        let mut stack = vec![root.to_path_buf()];
        let mut scanned_files = 0usize;

        while let Some(dir) = stack.pop() {
            let Ok(rd) = fs::read_dir(&dir) else {
                continue;
            };
            for item in rd.flatten() {
                let path = item.path();
                let Ok(meta) = item.metadata() else {
                    continue;
                };
                if meta.is_dir() {
                    let name_low = item.file_name().to_string_lossy().to_ascii_lowercase();
                    if !IGNORED_DIRS.contains(&name_low.as_str())
                        && !path.starts_with(&vault_dir)
                    {
                        stack.push(path);
                    }
                    continue;
                }
                if !meta.is_file() {
                    continue;
                }
                scanned_files += 1;
                if scanned_files > 25_000 {
                    break;
                }

                let size = meta.len();
                if size == 0 || size > max_file {
                    continue;
                }
                let fname = item.file_name().to_string_lossy().to_string();
                if fname.starts_with("~$") || fname.ends_with(".tmp") {
                    continue;
                }

                let full_str = path.display().to_string();
                let key = full_str.to_ascii_lowercase();
                seen_paths.insert(key.clone());

                let mtime = file_mtime_unix(&meta);
                if let Some(&idx) = existing_by_path.get(&key) {
                    let ent = &mut inner.catalog.entries[idx];
                    // File returned on disk
                    if ent.is_deleted_on_disk {
                        ent.is_deleted_on_disk = false;
                        ent.deleted_unix = None;
                    }
                    // Unchanged file -> skip re-hashing
                    if ent.size == size && ent.modified_unix == mtime {
                        continue;
                    }
                }

                if current_used >= max_vault {
                    continue;
                }

                if let Ok((sha256, comp_sz, is_new_blob)) = snapshot_file_to_blob(&path, &blobs_dir)
                {
                    if is_new_blob {
                        current_used = current_used.saturating_add(comp_sz);
                    }
                    if let Some(&idx) = existing_by_path.get(&key) {
                        let ent = &mut inner.catalog.entries[idx];
                        ent.size = size;
                        ent.compressed_size = comp_sz;
                        ent.sha256 = sha256;
                        ent.modified_unix = mtime;
                        ent.backed_up_unix = now;
                        ent.is_deleted_on_disk = false;
                        ent.deleted_unix = None;
                    } else {
                        let id = inner.catalog.next_id;
                        inner.catalog.next_id += 1;
                        let new_idx = inner.catalog.entries.len();
                        inner.catalog.entries.push(VaultEntry {
                            id,
                            original_path: full_str,
                            file_name: fname,
                            size,
                            compressed_size: comp_sz,
                            sha256,
                            modified_unix: mtime,
                            backed_up_unix: now,
                            deleted_unix: None,
                            is_deleted_on_disk: false,
                        });
                        existing_by_path.insert(key, new_idx);
                    }
                }
            }
        }
    }

    // Mark any previously tracked entry whose original file disappeared from disk as deleted!
    for ent in &mut inner.catalog.entries {
        let key = ent.original_path.to_ascii_lowercase();
        if !seen_paths.contains(&key) && !Path::new(&ent.original_path).exists() {
            if !ent.is_deleted_on_disk {
                ent.is_deleted_on_disk = true;
                ent.deleted_unix = Some(now);
            }
        }
    }

    inner.catalog.last_sync_unix = Some(now);
    gc_unused_blobs(inner)?;
    persist_state(inner)?;
    Ok(())
}

fn snapshot_file_to_blob(src: &Path, blobs_dir: &Path) -> Result<(String, u64, bool)> {
    // First pass: compute SHA-256
    let mut f = File::open(src)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let sha256 = hex::encode(hasher.finalize());
    let blob_path = blobs_dir.join(format!("{sha256}.gz"));
    if blob_path.exists() {
        let comp_sz = fs::metadata(&blob_path).map(|m| m.len()).unwrap_or(0);
        return Ok((sha256, comp_sz, false));
    }

    // Second pass: compress to temp file then rename atomically
    let tmp_path = blobs_dir.join(format!("{sha256}.gz.tmp"));
    let mut src_f = File::open(src)?;
    let out_f = File::create(&tmp_path)?;
    let mut enc = GzEncoder::new(out_f, Compression::fast());
    loop {
        let n = src_f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        enc.write_all(&buf[..n])?;
    }
    enc.finish()?;
    fs::rename(&tmp_path, &blob_path)?;
    let comp_sz = fs::metadata(&blob_path).map(|m| m.len()).unwrap_or(0);
    Ok((sha256, comp_sz, true))
}

fn compute_unique_blob_bytes(entries: &[VaultEntry]) -> u64 {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut total = 0u64;
    for e in entries {
        if seen.insert(e.sha256.as_str()) {
            total = total.saturating_add(e.compressed_size);
        }
    }
    total
}

fn gc_unused_blobs(inner: &VaultInner) -> Result<()> {
    let blobs_dir = PathBuf::from(&inner.config.vault_dir).join("blobs");
    if !blobs_dir.is_dir() {
        return Ok(());
    }
    let live: HashSet<String> = inner
        .catalog
        .entries
        .iter()
        .map(|e| format!("{}.gz", e.sha256))
        .collect();
    if let Ok(rd) = fs::read_dir(&blobs_dir) {
        for ent in rd.flatten() {
            let fname = ent.file_name().to_string_lossy().to_string();
            if !live.contains(&fname) {
                let _ = fs::remove_file(ent.path());
            }
        }
    }
    Ok(())
}

fn persist_state(inner: &VaultInner) -> Result<()> {
    let dir = PathBuf::from(&inner.config.vault_dir);
    fs::create_dir_all(&dir)?;
    let cfg_json = serde_json::to_string_pretty(&inner.config)
        .map_err(|e| RecoveryError::InvalidStructure(e.to_string()))?;
    fs::write(dir.join("vault_config.json"), cfg_json)?;

    let cat_json = serde_json::to_string(&inner.catalog)
        .map_err(|e| RecoveryError::InvalidStructure(e.to_string()))?;
    fs::write(dir.join("vault_index.json"), cat_json)?;
    Ok(())
}

fn unique_output_path(dir: &Path, file_name: &str) -> PathBuf {
    let candidate = dir.join(file_name);
    if !candidate.exists() {
        return candidate;
    }
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("recovered");
    let ext = Path::new(file_name)
        .extension()
        .and_then(|s| s.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    for i in 1..10_000 {
        let p = dir.join(format!("{stem}_{i}{ext}"));
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{stem}_vault{ext}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_vault_protects_and_restores_deleted_file_bit_for_bit_sha256() {
        let base = std::env::temp_dir().join(format!(
            "revivedisk_vault_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let watched = base.join("watched_docs");
        let vault_dir = base.join("vault_store");
        let restore_dir = base.join("restored");
        fs::create_dir_all(&watched).unwrap();

        let original_file = watched.join("skripsi_final.txt");
        let payload = b"Bab 1 Pendahuluan: Data penting yang dilindungi ReviveDisk Recovery Vault!";
        let expected_sha = hex::encode(Sha256::digest(payload));
        fs::write(&original_file, payload).unwrap();

        let mgr = VaultManager::open_at(vault_dir);
        mgr.add_protected_folder(watched.display().to_string())
            .unwrap();
        let st1 = mgr.sync_now().unwrap();
        assert_eq!(st1.total_entries, 1);
        assert_eq!(st1.deleted_entries, 0);

        // Permanently delete original file from disk
        fs::remove_file(&original_file).unwrap();
        assert!(!original_file.exists());

        // Vault detects deletion and marks it recoverable
        let st2 = mgr.sync_now().unwrap();
        assert_eq!(st2.deleted_entries, 1);
        let entry = &st2.entries[0];
        assert!(entry.is_deleted_on_disk);
        assert_eq!(entry.sha256, expected_sha);

        // Restore from Vault and verify SHA-256 bit-for-bit!
        let restored = mgr.restore_entry(entry.id, &restore_dir).unwrap();
        assert!(restored.verified);
        assert_eq!(restored.sha256, expected_sha);
        let restored_bytes = fs::read(&restored.output_path).unwrap();
        assert_eq!(restored_bytes, payload);

        mgr.stop_watcher();
        let _ = fs::remove_dir_all(&base);
    }
}
