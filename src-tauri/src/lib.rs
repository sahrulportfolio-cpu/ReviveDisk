use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use recovery_core::io::RawReader;
use recovery_core::{
    build_winpe_bootable_media, create_disk_image, detect_preview_sidecars, inspect_disk_image,
    inspect_winpe_environment, is_running_as_admin, list_disk_smart_reports, list_system_volumes,
    open_folder_in_explorer, open_source_reader, probe_raid_array, relaunch_as_admin,
    repair_audio_file, repair_document_file, repair_video_file, search_lost_partitions,
    unlock_bitlocker_volume, ActiveScanSession, BitLockerUnlockResult, DiskSmartReport,
    ImageReport, LostPartition, MediaType, PreviewPayload, PreviewSidecarStatus, RaidConfig,
    RaidProbeResult, RaidReader, RecoveryReport, RepairReport, ScanControl, ScanMode, ScanSummary,
    VaultManager, VaultRestoreResult, VaultStatus, VolumeInfo, WinPeBuildReport, WinPeEnvironment,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State, Window};

struct ActiveSessionBundle {
    session: ActiveScanSession,
    summary: ScanSummary,
    volume: VolumeInfo,
}

struct AppState {
    bundle: Mutex<Option<Arc<ActiveSessionBundle>>>,
    control: Arc<ScanControl>,
    disk_images: Mutex<Vec<VolumeInfo>>,
    vault: Arc<VaultManager>,
}

#[derive(Serialize)]
struct SystemStatus {
    is_admin: bool,
    system_drive: String,
    desktop_path: Option<String>,
    documents_path: Option<String>,
    app_version: String,
    os_info: String,
}

#[derive(Serialize)]
struct CrashLogPayload {
    feature: String,
    message: String,
    details: String,
    timestamp_utc: String,
}

fn crash_log_path() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    base.join("ReviveDisk").join("last_crash.log")
}

fn sanitize_crash_text(input: &str) -> String {
    let mut out = input.to_string();
    if let Ok(profile) = std::env::var("USERPROFILE") {
        if !profile.is_empty() {
            out = out.replace(&profile, "C:\\Users\\<USER>");
            let lower_p = profile.to_ascii_lowercase();
            if lower_p != profile {
                // Case-insensitive basic replacement for common Windows paths
                let fwd = profile.replace('\\', "/");
                out = out.replace(&fwd, "C:/Users/<USER>");
            }
        }
    }
    if let Ok(user) = std::env::var("USERNAME") {
        if user.len() >= 3 {
            out = out.replace(&format!("\\{user}\\"), "\\<USER>\\");
            out = out.replace(&format!("/{user}/"), "/<USER>/");
        }
    }
    out
}

fn install_panic_hook() {
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "Unexpected Rust panic".to_string()
        };
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".to_string());
        let bt = std::backtrace::Backtrace::capture();
        let details = sanitize_crash_text(&format!(
            "Location: {location}\nVersion: {}\nOS: {} ({})\nBacktrace:\n{bt}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        ));
        let clean_msg = sanitize_crash_text(&msg);
        let ts = chrono::Utc::now().to_rfc3339();
        let payload = serde_json::json!({
            "feature": "Rust Backend Panic",
            "message": clean_msg,
            "details": details,
            "timestamp_utc": ts,
        });
        let path = crash_log_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&path, payload.to_string());
        prev_hook(info);
    }));
}

#[tauri::command]
fn take_last_crash_log() -> Option<CrashLogPayload> {
    let path = crash_log_path();
    let content = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let val: serde_json::Value = serde_json::from_str(&content).ok()?;
    Some(CrashLogPayload {
        feature: val
            .get("feature")
            .and_then(|v| v.as_str())
            .unwrap_or("Rust Backend Panic")
            .to_string(),
        message: val
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Unexpected crash")
            .to_string(),
        details: val
            .get("details")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        timestamp_utc: val
            .get("timestamp_utc")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
    })
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    // Strictly allow only ReviveDisk GitHub URLs for security
    const ALLOWED_PREFIX: &str = "https://github.com/sahrulportfolio-cpu/ReviveDisk";
    if !url.starts_with(ALLOWED_PREFIX) {
        return Err("URL eksternal tidak diizinkan.".to_string());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", &url])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Gagal membuka browser: {e}"))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = url;
        Err("Unsupported OS".to_string())
    }
}

#[derive(Serialize)]
struct LoadedSessionPayload {
    volume: VolumeInfo,
    summary: ScanSummary,
}

#[tauri::command]
fn get_system_status() -> SystemStatus {
    let system_drive = std::env::var("SystemDrive")
        .unwrap_or_else(|_| "C:".to_string())
        .to_ascii_uppercase();
    let user_profile = std::env::var("USERPROFILE").ok();
    let desktop_path = user_profile.as_ref().map(|p| {
        let one_drive = PathBuf::from(p).join("OneDrive").join("Desktop");
        if one_drive.exists() {
            one_drive.display().to_string()
        } else {
            PathBuf::from(p).join("Desktop").display().to_string()
        }
    });
    let documents_path = user_profile.as_ref().map(|p| {
        let one_drive = PathBuf::from(p).join("OneDrive").join("Documents");
        if one_drive.exists() {
            one_drive.display().to_string()
        } else {
            PathBuf::from(p).join("Documents").display().to_string()
        }
    });

    SystemStatus {
        is_admin: is_running_as_admin(),
        system_drive,
        desktop_path,
        documents_path,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        os_info: format!("Windows ({})", std::env::consts::ARCH),
    }
}

#[tauri::command]
fn relaunch_admin(app: AppHandle) -> Result<(), String> {
    relaunch_as_admin().map_err(|e| e.to_string())?;
    app.exit(0);
    Ok(())
}

#[tauri::command]
fn open_folder(path: String) -> Result<(), String> {
    open_folder_in_explorer(Path::new(&path)).map_err(|e| e.to_string())
}

#[tauri::command]
fn list_volumes(state: State<'_, AppState>) -> Vec<VolumeInfo> {
    let mut vols = list_system_volumes();
    if let Ok(imgs) = state.disk_images.lock() {
        vols.extend(imgs.iter().cloned());
    }
    vols
}

#[tauri::command]
fn add_disk_image(path: String, state: State<'_, AppState>) -> Result<VolumeInfo, String> {
    let info = inspect_disk_image(Path::new(&path)).map_err(|e| e.to_string())?;
    let mut imgs = state
        .disk_images
        .lock()
        .map_err(|_| "Gagal mengunci daftar disk image".to_string())?;
    if !imgs.iter().any(|v| v.id == info.id) {
        imgs.push(info.clone());
    }
    Ok(info)
}

#[tauri::command]
fn remove_disk_image(id: String, state: State<'_, AppState>) -> Result<(), String> {
    let mut imgs = state
        .disk_images
        .lock()
        .map_err(|_| "Gagal mengunci daftar disk image".to_string())?;
    imgs.retain(|v| v.id != id);
    Ok(())
}

#[tauri::command]
async fn start_scan(
    window: Window,
    volume: VolumeInfo,
    mode: ScanMode,
    partition_offset: Option<u64>,
    partition_length: Option<u64>,
    state: State<'_, AppState>,
) -> Result<ScanSummary, String> {
    state.control.reset();
    let control = Arc::clone(&state.control);
    let is_image = volume.media_type == MediaType::DiskImage;

    let vol_clone = volume.clone();
    let vol_id = volume.id.clone();
    let dev_path = volume.device_path.clone();
    let mount = volume.mount_point.clone();
    let part_override = match (partition_offset, partition_length) {
        (Some(off), Some(len)) => Some((off, len)),
        _ => None,
    };

    let result = tokio::task::spawn_blocking(move || {
        ActiveScanSession::scan_source(
            vol_id,
            dev_path,
            mount,
            is_image,
            mode,
            part_override,
            &control,
            |progress| {
                let _ = window.emit("scan-progress", progress);
            },
        )
    })
    .await
    .map_err(|e| format!("Task scan gagal: {e}"))?
    .map_err(|e| e.to_string())?;

    let (session, summary) = result;
    let mut guard = state
        .bundle
        .lock()
        .map_err(|_| "Gagal menyimpan sesi scan".to_string())?;
    *guard = Some(Arc::new(ActiveSessionBundle {
        session,
        summary: summary.clone(),
        volume: vol_clone,
    }));

    Ok(summary)
}

#[tauri::command]
fn pause_scan(state: State<'_, AppState>) {
    state.control.pause();
}

#[tauri::command]
fn resume_scan(state: State<'_, AppState>) {
    state.control.resume();
}

#[tauri::command]
fn cancel_scan(state: State<'_, AppState>) {
    state.control.cancel();
}

#[tauri::command]
async fn find_lost_partitions(
    window: Window,
    volume: VolumeInfo,
    state: State<'_, AppState>,
) -> Result<Vec<LostPartition>, String> {
    state.control.reset();
    let control = Arc::clone(&state.control);
    let dev_path = volume.device_path.clone();

    tokio::task::spawn_blocking(move || {
        let reader = open_source_reader(&dev_path)?;
        search_lost_partitions(reader.as_ref(), &control, |progress| {
            let _ = window.emit("lost-partition-progress", progress);
        })
    })
    .await
    .map_err(|e| format!("Task pencarian partisi gagal: {e}"))?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_scan_session(path: String, state: State<'_, AppState>) -> Result<(), String> {
    let bundle = {
        let guard = state
            .bundle
            .lock()
            .map_err(|_| "Gagal mengakses sesi scan".to_string())?;
        guard
            .as_ref()
            .map(Arc::clone)
            .ok_or_else(|| "Belum ada sesi scan aktif untuk disimpan".to_string())?
    };
    tokio::task::spawn_blocking(move || {
        bundle
            .session
            .save_to_file(&bundle.summary, &bundle.volume, Path::new(&path))
    })
    .await
    .map_err(|e| format!("Task simpan sesi gagal: {e}"))?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn load_scan_session(
    path: String,
    state: State<'_, AppState>,
) -> Result<LoadedSessionPayload, String> {
    let loaded = tokio::task::spawn_blocking(move || {
        ActiveScanSession::load_from_file(Path::new(&path))
    })
    .await
    .map_err(|e| format!("Task muat sesi gagal: {e}"))?
    .map_err(|e| e.to_string())?;

    let (session, summary, volume) = loaded;

    // Register loaded disk image in sidebar if it's an image file
    if volume.media_type == MediaType::DiskImage {
        if let Ok(mut imgs) = state.disk_images.lock() {
            if !imgs.iter().any(|v| v.id == volume.id) {
                imgs.push(volume.clone());
            }
        }
    }

    let mut guard = state
        .bundle
        .lock()
        .map_err(|_| "Gagal menyimpan sesi hasil muat".to_string())?;
    *guard = Some(Arc::new(ActiveSessionBundle {
        session,
        summary: summary.clone(),
        volume: volume.clone(),
    }));

    Ok(LoadedSessionPayload { volume, summary })
}

#[tauri::command]
async fn preview_entry(
    entry_id: u64,
    state: State<'_, AppState>,
) -> Result<PreviewPayload, String> {
    let bundle = {
        let guard = state
            .bundle
            .lock()
            .map_err(|_| "Gagal mengakses sesi scan".to_string())?;
        guard
            .as_ref()
            .map(Arc::clone)
            .ok_or_else(|| "Belum ada sesi scan aktif".to_string())?
    };
    tokio::task::spawn_blocking(move || bundle.session.preview_entry(entry_id))
        .await
        .map_err(|e| format!("Task pratinjau gagal: {e}"))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn recover_selected(
    entry_ids: Vec<u64>,
    destination_dir: String,
    preserve_structure: bool,
    only_verified: bool,
    state: State<'_, AppState>,
) -> Result<RecoveryReport, String> {
    let bundle = {
        let guard = state
            .bundle
            .lock()
            .map_err(|_| "Gagal mengakses sesi scan".to_string())?;
        guard
            .as_ref()
            .map(Arc::clone)
            .ok_or_else(|| "Belum ada sesi scan aktif".to_string())?
    };
    tokio::task::spawn_blocking(move || {
        bundle.session.recover_entries(
            &entry_ids,
            &PathBuf::from(destination_dir),
            preserve_structure,
            only_verified,
        )
    })
    .await
    .map_err(|e| format!("Task pemulihan gagal: {e}"))?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn backup_volume_image(
    window: Window,
    volume: VolumeInfo,
    output_path: String,
    state: State<'_, AppState>,
) -> Result<ImageReport, String> {
    state.control.reset();
    let control = Arc::clone(&state.control);
    let is_image = volume.media_type == MediaType::DiskImage;
    let dev_path = volume.device_path.clone();
    let mount = volume.mount_point.clone();

    tokio::task::spawn_blocking(move || {
        create_disk_image(
            &dev_path,
            mount.as_deref(),
            is_image,
            &PathBuf::from(output_path),
            &control,
            |progress| {
                let _ = window.emit("image-progress", progress);
            },
        )
    })
    .await
    .map_err(|e| format!("Task backup gagal: {e}"))?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_disk_smart() -> Result<Vec<DiskSmartReport>, String> {
    tokio::task::spawn_blocking(list_disk_smart_reports)
        .await
        .map_err(|e| format!("Gagal membaca S.M.A.R.T. disk: {e}"))
}

#[tauri::command]
async fn repair_video(
    input_path: String,
    reference_path: Option<String>,
    output_path: String,
) -> Result<RepairReport, String> {
    tokio::task::spawn_blocking(move || {
        let ref_pb = reference_path
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from);
        repair_video_file(
            Path::new(&input_path),
            ref_pb.as_deref(),
            Path::new(&output_path),
        )
    })
    .await
    .map_err(|e| format!("Task Video Repair gagal: {e}"))?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn repair_document(input_path: String, output_path: String) -> Result<RepairReport, String> {
    tokio::task::spawn_blocking(move || {
        repair_document_file(Path::new(&input_path), Path::new(&output_path))
    })
    .await
    .map_err(|e| format!("Task Document Repair gagal: {e}"))?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn repair_audio(input_path: String, output_path: String) -> Result<RepairReport, String> {
    tokio::task::spawn_blocking(move || {
        repair_audio_file(Path::new(&input_path), Path::new(&output_path))
    })
    .await
    .map_err(|e| format!("Task Audio Repair gagal: {e}"))?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn repair_scan_entry(
    entry_id: u64,
    output_path: String,
    reference_path: Option<String>,
    state: State<'_, AppState>,
) -> Result<RepairReport, String> {
    let bundle = {
        let guard = state
            .bundle
            .lock()
            .map_err(|_| "Gagal mengakses sesi scan".to_string())?;
        guard
            .as_ref()
            .map(Arc::clone)
            .ok_or_else(|| "Belum ada sesi scan aktif".to_string())?
    };
    let ref_pb = reference_path
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    tokio::task::spawn_blocking(move || {
        bundle
            .session
            .extract_and_repair_entry(entry_id, Path::new(&output_path), ref_pb.as_deref())
    })
    .await
    .map_err(|e| format!("Task perbaikan gagal: {e}"))?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn unlock_bitlocker(
    drive_letter: String,
    secret: String,
    use_password: bool,
) -> Result<BitLockerUnlockResult, String> {
    tokio::task::spawn_blocking(move || unlock_bitlocker_volume(&drive_letter, &secret, use_password))
        .await
        .map_err(|e| format!("Task BitLocker unlock gagal: {e}"))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn probe_raid(config: RaidConfig) -> Result<RaidProbeResult, String> {
    tokio::task::spawn_blocking(move || probe_raid_array(&config))
        .await
        .map_err(|e| format!("Task RAID probe gagal: {e}"))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn scan_raid_array(
    window: Window,
    config: RaidConfig,
    mode: ScanMode,
    state: State<'_, AppState>,
) -> Result<LoadedSessionPayload, String> {
    state.control.reset();
    let control = Arc::clone(&state.control);
    let raid_name = if config.name.trim().is_empty() {
        format!("Virtual {:?}", config.level)
    } else {
        config.name.clone()
    };

    let (session, summary, virtual_vol) = tokio::task::spawn_blocking(move || {
        let reader = RaidReader::open(&config)?;
        let total_bytes = reader.size();
        let sector_size = reader.sector_size();
        let reader_arc: Arc<dyn recovery_core::io::RawReader> = Arc::new(reader);
        let vol_id = format!("raid:{}", raid_name);
        let dev_path = format!("raid://{}", raid_name);

        let (session, summary) = ActiveScanSession::scan_with_reader(
            reader_arc,
            vol_id.clone(),
            dev_path.clone(),
            None,
            true,
            mode,
            None,
            &control,
            |progress| {
                let _ = window.emit("scan-progress", progress);
            },
        )?;

        let virtual_vol = VolumeInfo {
            id: vol_id,
            display_name: raid_name.clone(),
            device_path: dev_path,
            mount_point: None,
            label: raid_name,
            file_system: summary.file_system.clone(),
            total_bytes,
            free_bytes: 0,
            media_type: MediaType::DiskImage,
            trim_enabled: Some(false),
            is_system_drive: false,
            requires_admin: false,
            physical_disk_index: None,
            sector_size,
            is_bitlocker: false,
            bitlocker_info: None,
        };

        Ok::<_, recovery_core::RecoveryError>((session, summary, virtual_vol))
    })
    .await
    .map_err(|e| format!("Task RAID scan gagal: {e}"))?
    .map_err(|e| e.to_string())?;

    let mut guard = state
        .bundle
        .lock()
        .map_err(|_| "Gagal menyimpan sesi scan RAID".to_string())?;
    *guard = Some(Arc::new(ActiveSessionBundle {
        session,
        summary: summary.clone(),
        volume: virtual_vol.clone(),
    }));

    Ok(LoadedSessionPayload {
        volume: virtual_vol,
        summary,
    })
}

#[tauri::command]
fn vault_get_status(state: State<'_, AppState>) -> VaultStatus {
    state.vault.status()
}

#[tauri::command]
async fn vault_update_config(
    enabled: Option<bool>,
    protected_folders: Option<Vec<String>>,
    max_vault_bytes: Option<u64>,
    max_file_bytes: Option<u64>,
    state: State<'_, AppState>,
) -> Result<VaultStatus, String> {
    let vault = Arc::clone(&state.vault);
    tokio::task::spawn_blocking(move || {
        vault.update_config(enabled, protected_folders, max_vault_bytes, max_file_bytes)
    })
    .await
    .map_err(|e| format!("Task Vault config gagal: {e}"))?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn vault_add_folder(
    folder: String,
    state: State<'_, AppState>,
) -> Result<VaultStatus, String> {
    let vault = Arc::clone(&state.vault);
    tokio::task::spawn_blocking(move || vault.add_protected_folder(folder))
        .await
        .map_err(|e| format!("Task tambah folder Vault gagal: {e}"))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn vault_remove_folder(
    folder: String,
    state: State<'_, AppState>,
) -> Result<VaultStatus, String> {
    let vault = Arc::clone(&state.vault);
    tokio::task::spawn_blocking(move || vault.remove_protected_folder(&folder))
        .await
        .map_err(|e| format!("Task hapus folder Vault gagal: {e}"))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn vault_sync_now(state: State<'_, AppState>) -> Result<VaultStatus, String> {
    let vault = Arc::clone(&state.vault);
    tokio::task::spawn_blocking(move || vault.sync_now())
        .await
        .map_err(|e| format!("Task sinkronisasi Vault gagal: {e}"))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn vault_restore_entry(
    entry_id: u64,
    destination_dir: String,
    state: State<'_, AppState>,
) -> Result<VaultRestoreResult, String> {
    let vault = Arc::clone(&state.vault);
    tokio::task::spawn_blocking(move || vault.restore_entry(entry_id, Path::new(&destination_dir)))
        .await
        .map_err(|e| format!("Task restore Vault gagal: {e}"))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn vault_purge_entry(
    entry_id: u64,
    state: State<'_, AppState>,
) -> Result<VaultStatus, String> {
    let vault = Arc::clone(&state.vault);
    tokio::task::spawn_blocking(move || vault.purge_entry(entry_id))
        .await
        .map_err(|e| format!("Task hapus item Vault gagal: {e}"))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn vault_clear(state: State<'_, AppState>) -> Result<VaultStatus, String> {
    let vault = Arc::clone(&state.vault);
    tokio::task::spawn_blocking(move || vault.clear_vault())
        .await
        .map_err(|e| format!("Task bersihkan Vault gagal: {e}"))?
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_preview_sidecars() -> PreviewSidecarStatus {
    detect_preview_sidecars()
}

#[tauri::command]
async fn inspect_winpe_env() -> Result<WinPeEnvironment, String> {
    tokio::task::spawn_blocking(inspect_winpe_environment)
        .await
        .map_err(|e| format!("Task inspeksi WinPE gagal: {e}"))
}

#[tauri::command]
async fn build_winpe_media(
    window: Window,
    usb_disk_number: Option<u32>,
    staging_dir: Option<String>,
    custom_winre_path: Option<String>,
) -> Result<WinPeBuildReport, String> {
    tokio::task::spawn_blocking(move || {
        let stage_pb = staging_dir.filter(|s| !s.trim().is_empty()).map(PathBuf::from);
        let winre_pb = custom_winre_path
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from);
        build_winpe_bootable_media(
            usb_disk_number,
            stage_pb.as_deref(),
            winre_pb.as_deref(),
            |prog| {
                let _ = window.emit("winpe-progress", prog);
            },
        )
    })
    .await
    .map_err(|e| format!("Task pembuatan WinPE gagal: {e}"))?
    .map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    install_panic_hook();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            bundle: Mutex::new(None),
            control: Arc::new(ScanControl::new()),
            disk_images: Mutex::new(Vec::new()),
            vault: Arc::new(VaultManager::open_default()),
        })
        .invoke_handler(tauri::generate_handler![
            get_system_status,
            take_last_crash_log,
            open_external_url,
            relaunch_admin,
            open_folder,
            list_volumes,
            list_disk_smart,
            add_disk_image,
            remove_disk_image,
            start_scan,
            pause_scan,
            resume_scan,
            cancel_scan,
            find_lost_partitions,
            save_scan_session,
            load_scan_session,
            preview_entry,
            recover_selected,
            backup_volume_image,
            repair_video,
            repair_document,
            repair_audio,
            repair_scan_entry,
            unlock_bitlocker,
            probe_raid,
            scan_raid_array,
            vault_get_status,
            vault_update_config,
            vault_add_folder,
            vault_remove_folder,
            vault_sync_now,
            vault_restore_entry,
            vault_purge_entry,
            vault_clear,
            get_preview_sidecars,
            inspect_winpe_env,
            build_winpe_media,
        ])
        .run(tauri::generate_context!())
        .expect("Gagal menjalankan ReviveDisk");
}
