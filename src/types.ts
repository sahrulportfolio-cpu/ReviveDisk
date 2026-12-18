export type ScanMode = "quick" | "deep" | "combined" | "camera";

export type MediaType = "ssd" | "hdd" | "removable" | "disk_image" | "unknown";

export interface VolumeInfo {
  id: string;
  display_name: string;
  device_path: string;
  mount_point: string | null;
  label: string;
  file_system: string;
  total_bytes: number;
  free_bytes: number;
  media_type: MediaType;
  trim_enabled: boolean | null;
  is_system_drive: boolean;
  requires_admin: boolean;
  physical_disk_index: number | null;
  sector_size: number;
  is_bitlocker?: boolean;
  bitlocker_info?: string | null;
}

export type FileCategory =
  | "pictures"
  | "videos"
  | "documents"
  | "audio"
  | "archives"
  | "other";

export type RecoveryChance = "high" | "medium" | "low" | "unknown";

export type IntegrityStatus = "verified" | "zeroed" | "corrupted" | "unchecked";

export type RecoveryVerdict =
  | "recoverable"
  | "repairable"
  | "impossible_trim"
  | "impossible_overwritten"
  | "impossible_empty"
  | "impossible_encrypted"
  | "uncertain";

export interface RecoveredEntry {
  id: number;
  mft_record: number;
  name: string;
  full_path: string;
  extension: string;
  category: FileCategory;
  size: number;
  is_deleted: boolean;
  is_directory: boolean;
  is_resident: boolean;
  created_unix: number | null;
  modified_unix: number | null;
  recovery_chance: RecoveryChance;
  overwritten_clusters: number;
  total_clusters: number;
  source_method: string;
  is_system_noise: boolean;
  relevance_score: number;
  integrity: IntegrityStatus;
  integrity_note: string | null;
}

export interface ScanProgress {
  phase: string;
  scanned_records: number;
  total_records: number;
  found_deleted: number;
  found_active: number;
  percent: number;
  elapsed_ms: number;
}

export interface SystemStatus {
  is_admin: boolean;
  system_drive: string;
  desktop_path: string | null;
  documents_path: string | null;
  app_version?: string;
  os_info?: string;
}

export interface CrashLogPayload {
  feature: string;
  message: string;
  details: string;
  timestamp_utc: string;
}

export interface ScanSummary {
  volume_id: string;
  device_path: string;
  file_system: string;
  partition_offset: number;
  cluster_size: number;
  total_mft_records: number;
  deleted_files: number;
  active_files: number;
  verified_deleted_files: number;
  oldest_deleted_unix: number | null;
  newest_deleted_unix: number | null;
  oldest_verified_unix: number | null;
  oldest_deleted_name: string | null;
  elapsed_ms: number;
  entries: RecoveredEntry[];
}

export interface PreviewPayload {
  kind:
    | "image"
    | "pdf"
    | "video"
    | "audio"
    | "text"
    | "hex"
    | "empty"
    | "unsupported";
  mime: string | null;
  text_content: string | null;
  base64_data: string | null;
  hex_dump: string;
  previewed_bytes: number;
  total_size: number;
  truncated: boolean;
  integrity: IntegrityStatus;
  integrity_note: string | null;
}

export interface RecoveredFileResult {
  entry_id: number;
  name: string;
  output_path: string;
  bytes_written: number;
  sha256: string;
  success: boolean;
  skipped_corrupt: boolean;
  integrity: IntegrityStatus;
  error: OptionString;
}

type OptionString = string | null;

export interface RecoveryReport {
  destination_dir: string;
  recovered_count: number;
  failed_count: number;
  skipped_corrupt_count: number;
  total_bytes: number;
  files: RecoveredFileResult[];
}

export interface ImageProgress {
  bytes_copied: number;
  total_bytes: number;
  bad_sectors: number;
  percent: number;
  elapsed_ms: number;
}

export interface ImageReport {
  source_path: string;
  output_path: string;
  bytes_copied: number;
  bad_sectors: number;
  elapsed_ms: number;
}

export interface LostPartition {
  offset_bytes: number;
  length_bytes: number;
  fs_type: string;
  via_backup_boot: boolean;
  is_listed_in_table: boolean;
  mft_verified: boolean;
}

export interface LoadedSessionPayload {
  volume: VolumeInfo;
  summary: ScanSummary;
}

export type DiskHealthLevel = "healthy" | "caution" | "critical" | "unknown";

export interface SmartAttribute {
  id: number;
  name: string;
  current: number;
  worst: number;
  raw_value: number;
  status: "ok" | "warning" | "critical" | string;
  display_value: string;
}

export interface DiskSmartReport {
  physical_disk_index: number;
  device_path: string;
  drive_letters: string[];
  model: string;
  serial_number: string;
  firmware_revision: string;
  bus_type: string;
  media_type: MediaType;
  total_bytes: number;
  health_level: DiskHealthLevel;
  health_score: number;
  predict_failure: boolean;
  temperature_celsius: number | null;
  temperature_warning_c: number | null;
  temperature_critical_c: number | null;
  wear_level_percent: number | null;
  available_spare_percent: number | null;
  power_on_hours: number | null;
  power_cycles: number | null;
  reallocated_sectors: number | null;
  pending_sectors: number | null;
  uncorrectable_errors: number | null;
  media_errors: number | null;
  data_written_bytes: number | null;
  data_read_bytes: number | null;
  recommend_backup: boolean;
  warnings: string[];
  attributes: SmartAttribute[];
  requires_admin: boolean;
  protocol_source: string;
}

export interface RepairDetails {
  video_frames_recovered: number | null;
  audio_frames_recovered: number | null;
  keyframes_recovered: number | null;
  codec_detected: string | null;
  estimated_duration_secs: number | null;
  used_reference_video: boolean;
  objects_recovered: number | null;
  subfiles_recovered: string[];
  extracted_text_preview: string | null;
}

export interface RepairReport {
  input_path: string;
  output_path: string;
  format: string;
  success: boolean;
  verified_after_repair: boolean;
  integrity_status: IntegrityStatus;
  input_bytes: number;
  output_bytes: number;
  output_sha256: string;
  summary: string;
  actions_taken: string[];
  warnings: string[];
  details: RepairDetails;
}


export type RaidLevel = "raid0" | "raid1" | "raid5" | "raid6" | "raid10" | "jbod";
export type Raid5ParityLayout =
  | "left_synchronous"
  | "left_asynchronous"
  | "right_synchronous"
  | "right_asynchronous";

export interface RaidMemberSpec {
  device_path: string | null;
  start_offset: number;
}

export interface RaidConfig {
  name: string;
  level: RaidLevel;
  stripe_size: number;
  parity_layout: Raid5ParityLayout;
  members: RaidMemberSpec[];
}

export interface RaidProbeResult {
  valid: boolean;
  virtual_size: number;
  detected_fs: string;
  partitions_found: number;
  degraded: boolean;
  notes: string;
}

export interface BitLockerUnlockResult {
  success: boolean;
  drive_letter: string;
  message: string;
}

export interface VaultConfig {
  enabled: boolean;
  vault_dir: string;
  protected_folders: string[];
  max_vault_bytes: number;
  max_file_bytes: number;
}

export interface VaultEntry {
  id: number;
  original_path: string;
  file_name: string;
  size: number;
  compressed_size: number;
  sha256: string;
  modified_unix: number;
  backed_up_unix: number;
  deleted_unix: number | null;
  is_deleted_on_disk: boolean;
}

export interface VaultStatus {
  config: VaultConfig;
  watcher_running: boolean;
  total_entries: number;
  deleted_entries: number;
  vault_used_bytes: number;
  last_sync_unix: number | null;
  entries: VaultEntry[];
}

export interface VaultRestoreResult {
  entry_id: number;
  output_path: string;
  bytes_written: number;
  sha256: string;
  verified: boolean;
}

export interface PreviewSidecarStatus {
  ffmpeg_path: string | null;
  libreoffice_path: string | null;
}

export interface UsbDiskCandidate {
  disk_number: number;
  friendly_name: string;
  size_bytes: number;
  bus_type: string;
  is_system: boolean;
  is_boot: boolean;
  drive_letters: string[];
}

export interface WinPeEnvironment {
  is_admin: boolean;
  winre_wim_path: string | null;
  dism_available: boolean;
  bcdboot_available: boolean;
  current_exe_path: string;
  usb_disks: UsbDiskCandidate[];
  notes: string[];
}

export interface WinPeProgress {
  step: number;
  total_steps: number;
  percent: number;
  message: string;
}

export interface WinPeBuildReport {
  success: boolean;
  target_description: string;
  winre_source: string;
  output_location: string;
  summary: string;
  steps_log: string[];
}
