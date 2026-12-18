use std::cmp::Ordering;

use crate::types::{FileCategory, IntegrityStatus, RecoveredEntry, RecoveryChance};

/// Path segments (case-insensitive) that belong to Windows OS, application caches, games, or build artifacts.
const NOISE_PATH_SEGMENTS: &[&str] = &[
    "windows",
    "windowsapps",
    "programdata",
    "appdata",
    "program files",
    "program files (x86)",
    "system volume information",
    "perflogs",
    "$extend",
    "$windows.~bt",
    "$windows.~ws",
    "$sysreset",
    "msocache",
    "winsxs",
    "prefetch",
    "softwaredistribution",
    "driverstore",
    "drivers",
    "assembly",
    "installer",
    "package cache",
    "servicing",
    "catroot",
    "catroot2",
    "recovery",
    "boot",
    "efi",
    "temp",
    "tmp",
    "cache",
    "caches",
    "logs",
    "telemetry",
    "wer",
    "minidump",
    "livekernelreports",
    "onedrivetemp",
    "node_modules",
    ".git",
    ".hg",
    ".svn",
    "__pycache__",
    ".venv",
    ".cache",
    ".cargo",
    ".rustup",
    ".npm",
    ".nuget",
    ".gradle",
    ".m2",
    ".vscode",
    ".cursor",
    ".gemini",
    ".agents",
    ".docker",
    "cache2",
    "code cache",
    "gpucache",
    "dawngpucache",
    "dawnwebgpucache",
    "shadercache",
    "webcache",
    "crashdumps",
    "steamapps",
    "epic games",
    "riot games",
    "xboxgames",
    "ea games",
    "ubisoft",
    "microsoft",
    "edge",
    "chrome",
    "chromium",
    "firefox",
    "mozilla",
    "nvidia",
    "amd",
    "intel",
    "redist",
    "directx",
    "vcredist",
];

/// Extensions that are overwhelmingly OS internals, caches, dumps, binaries, fonts, or forensic artifacts.
const NOISE_EXTENSIONS: &[&str] = &[
    "tmp",
    "temp",
    "log",
    "etl",
    "evtx",
    "regf",
    "dmp",
    "mdmp",
    "hdmp",
    "pf",
    "dll",
    "sys",
    "drv",
    "ocx",
    "cpl",
    "scr",
    "mui",
    "cat",
    "cab",
    "msi",
    "msp",
    "mst",
    "exe",
    "com",
    "elf",
    "dex",
    "class",
    "wasm",
    "pcap",
    "pcapng",
    "chm",
    "ini",
    "inf",
    "reg",
    "dat",
    "db",
    "db-wal",
    "db-shm",
    "db-journal",
    "sqlite",
    "sqlite3",
    "sqlite-wal",
    "sqlite-shm",
    "ldb",
    "sst",
    "lnk",
    "manifest",
    "mum",
    "cdf-ms",
    "man",
    "pri",
    "winmd",
    "tlb",
    "pdb",
    "obj",
    "lib",
    "exp",
    "ilk",
    "pch",
    "pyc",
    "pyo",
    "rlib",
    "rmeta",
    "swp",
    "swo",
    "part",
    "crdownload",
    "ico",
    "cur",
    "ani",
    "fon",
    "ttf",
    "otf",
    "woff",
    "woff2",
    "nls",
    "pak",
    "asar",
    "vdf",
    "blf",
    "regtrans-ms",
    "xml",
    "vhd",
    "qcow2",
];

/// Exact filenames (case-insensitive) generated automatically by Windows.
const NOISE_EXACT_NAMES: &[&str] = &[
    "thumbs.db",
    "desktop.ini",
    "ntuser.dat",
    "usrclass.dat",
    "pagefile.sys",
    "hiberfil.sys",
    "swapfile.sys",
    "bootmgr",
    "bootnxt",
    "bootstat.dat",
];

/// Path segments that strongly indicate personal user files (photos, videos, assignments, work docs).
const PERSONAL_FOLDER_HINTS: &[&str] = &[
    "desktop",
    "documents",
    "dokumen",
    "downloads",
    "pictures",
    "photos",
    "foto",
    "videos",
    "video",
    "music",
    "onedrive",
    "camera roll",
    "screenshots",
    "dcim",
    "camera",
    "tugas",
    "kuliah",
    "skripsi",
    "kerja",
    "kantor",
    "whatsapp",
    "telegram",
];

/// Classifies whether an entry is Windows system/cache/temp noise and computes a user-centric
/// relevance score so personal photos, videos, and work/study documents rank at the top.
pub fn classify_and_score_entry(entry: &mut RecoveredEntry) {
    let name_lower = entry.name.to_ascii_lowercase();
    let path_lower = entry.full_path.to_ascii_lowercase();
    let ext_lower = entry.extension.to_ascii_lowercase();

    // Extract directory segments (exclude the filename itself at the end).
    let segments: Vec<&str> = path_lower
        .split(['\\', '/'])
        .filter(|s| !s.is_empty())
        .collect();
    let dir_segments = if segments.len() > 1 {
        &segments[..segments.len() - 1]
    } else {
        &[][..]
    };

    let in_noise_dir = dir_segments
        .iter()
        .any(|seg| NOISE_PATH_SEGMENTS.contains(seg));

    let in_recycle_bin = dir_segments
        .iter()
        .any(|seg| *seg == "$recycle.bin" || seg.starts_with("$recycle.bin"));
    let is_recycle_meta = in_recycle_bin && name_lower.starts_with("$i");
    let is_recycle_restored = in_recycle_bin && !is_recycle_meta && !name_lower.starts_with("$r");
    let is_recycle_data = (in_recycle_bin && name_lower.starts_with("$r")) || is_recycle_restored;

    let is_meta_dollar_name = (name_lower.starts_with('$') && !is_recycle_data) || is_recycle_meta;
    let is_office_lock = name_lower.starts_with("~$");
    let is_exact_noise_name = NOISE_EXACT_NAMES.contains(&name_lower.as_str())
        || name_lower.starts_with("ntuser.dat")
        || name_lower.starts_with("usrclass.dat")
        || name_lower.starts_with("iconcache")
        || name_lower.starts_with("thumbcache");

    let is_deep_carved = entry.source_method.contains("Deep Scan");
    let is_noise_ext = !ext_lower.is_empty()
        && (NOISE_EXTENSIONS.contains(&ext_lower.as_str())
            || (is_deep_carved && matches!(ext_lower.as_str(), "svg" | "gz" | "zst" | "lz4" | "bz2" | "xz")));

    // Tiny media files are almost always UI icons, browser sprites, or app thumbnails.
    let is_tiny_media = match entry.category {
        FileCategory::Pictures => entry.size < if is_deep_carved { 8 * 1024 } else { 5 * 1024 },
        FileCategory::Videos => entry.size < if is_deep_carved { 32 * 1024 } else { 16 * 1024 },
        FileCategory::Audio => entry.size < if is_deep_carved { 16 * 1024 } else { 8 * 1024 },
        _ => false,
    };

    let is_system_noise = entry.size == 0
        || in_noise_dir
        || is_meta_dollar_name
        || is_office_lock
        || is_exact_noise_name
        || is_noise_ext
        || is_tiny_media;

    // --- Relevance score computation ---
    let mut score: i32 = 0;

    if is_system_noise {
        score -= 500;
    }

    // 1. Category priority: Photos, Videos, and Study/Work Documents rank highest.
    score += match entry.category {
        FileCategory::Pictures => 160,
        FileCategory::Videos => 160,
        FileCategory::Documents => 150,
        FileCategory::Archives => 85,
        FileCategory::Audio => 80,
        FileCategory::Other => 10,
    };

    // 2. Folder location boost: personal folders & Recycle Bin actual data ($R*).
    let under_users = dir_segments.iter().any(|seg| *seg == "users");
    let has_personal_hint = dir_segments
        .iter()
        .any(|seg| PERSONAL_FOLDER_HINTS.iter().any(|hint| seg.contains(hint)));

    if !in_noise_dir {
        if under_users && has_personal_hint {
            score += 90;
        } else if has_personal_hint {
            score += 65;
        } else if is_recycle_data {
            score += 55;
        } else if !dir_segments.iter().any(|seg| *seg == "[orphan]") {
            score += 20;
        }
    }

    // 3. Recovery health & real disk integrity verification weight.
    score += match entry.recovery_chance {
        RecoveryChance::High => 70,
        RecoveryChance::Medium => 30,
        RecoveryChance::Unknown => 10,
        RecoveryChance::Low => -40,
    };

    score += match entry.integrity {
        IntegrityStatus::Verified => 120,
        IntegrityStatus::Unchecked => 0,
        IntegrityStatus::Zeroed | IntegrityStatus::Corrupted => -450,
    };

    // 4. Realistic file size bonus.
    if entry.size == 0 {
        score -= 100;
    } else if entry.size >= 1_048_576 {
        score += 35;
    } else if entry.size >= 50 * 1024 {
        score += 25;
    } else if entry.size >= 4 * 1024 {
        score += 12;
    }

    entry.is_system_noise = is_system_noise;
    entry.relevance_score = score;
}

/// Scores every entry and sorts in-place by default user relevance:
/// highest relevance_score -> newest modified_unix -> largest size -> name A-Z.
pub fn apply_relevance_and_sort(entries: &mut [RecoveredEntry]) {
    for entry in entries.iter_mut() {
        classify_and_score_entry(entry);
    }

    entries.sort_by(|a, b| {
        b.relevance_score
            .cmp(&a.relevance_score)
            .then_with(|| b.modified_unix.unwrap_or(0).cmp(&a.modified_unix.unwrap_or(0)))
            .then_with(|| b.size.cmp(&a.size))
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// Comparator exposed for deterministic checks/tests.
pub fn compare_by_relevance(a: &RecoveredEntry, b: &RecoveredEntry) -> Ordering {
    b.relevance_score
        .cmp(&a.relevance_score)
        .then_with(|| b.modified_unix.unwrap_or(0).cmp(&a.modified_unix.unwrap_or(0)))
        .then_with(|| b.size.cmp(&a.size))
        .then_with(|| a.name.cmp(&b.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_entry(
        name: &str,
        full_path: &str,
        size: u64,
        chance: RecoveryChance,
        modified_unix: Option<i64>,
    ) -> RecoveredEntry {
        let ext = name
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default();
        let category = FileCategory::from_extension(&ext);
        RecoveredEntry {
            id: 1,
            mft_record: 100,
            name: name.to_string(),
            full_path: full_path.to_string(),
            extension: ext,
            category,
            size,
            is_deleted: true,
            is_directory: false,
            is_resident: false,
            created_unix: modified_unix,
            modified_unix,
            recovery_chance: chance,
            overwritten_clusters: 0,
            total_clusters: 1,
            source_method: "NTFS MFT".to_string(),
            is_system_noise: false,
            relevance_score: 0,
            integrity: IntegrityStatus::Unchecked,
            integrity_note: None,
        }
    }

    #[test]
    fn flags_windows_system_cache_and_tiny_icons_as_noise() {
        let mut dll = make_entry(
            "kernel32.dll",
            r"\Windows\System32\kernel32.dll",
            900_000,
            RecoveryChance::High,
            Some(1_700_000_000),
        );
        let mut chrome_cache = make_entry(
            "data_1.json",
            r"\Users\Budi\AppData\Local\Google\Chrome\User Data\Default\Cache\data_1.json",
            12_000,
            RecoveryChance::High,
            Some(1_700_000_000),
        );
        let mut tiny_icon = make_entry(
            "favicon.png",
            r"\Users\Budi\Downloads\favicon.png",
            1_200,
            RecoveryChance::High,
            Some(1_700_000_000),
        );
        let mut recycle_meta = make_entry(
            "$I4K9X2.jpg",
            r"\$Recycle.Bin\S-1-5-21\$I4K9X2.jpg",
            544,
            RecoveryChance::High,
            Some(1_700_000_000),
        );
        let mut zero_doc = make_entry(
            "kosong.docx",
            r"\Users\Budi\Documents\kosong.docx",
            0,
            RecoveryChance::High,
            Some(1_700_000_000),
        );

        for e in [
            &mut dll,
            &mut chrome_cache,
            &mut tiny_icon,
            &mut recycle_meta,
            &mut zero_doc,
        ] {
            classify_and_score_entry(e);
            assert!(
                e.is_system_noise,
                "Expected {} ({}) to be flagged as system noise",
                e.name,
                e.full_path
            );
        }
    }

    #[test]
    fn prioritizes_personal_photos_videos_docs_and_recycle_data() {
        let mut entries = vec![
            make_entry(
                "telemetry.log",
                r"\ProgramData\Microsoft\telemetry.log",
                80_000,
                RecoveryChance::High,
                Some(1_700_000_500),
            ),
            make_entry(
                "config.json",
                r"\Proyek\config.json",
                8_000,
                RecoveryChance::High,
                Some(1_700_000_400),
            ),
            make_entry(
                "$R4K9X2.jpg",
                r"\$Recycle.Bin\S-1-5-21\$R4K9X2.jpg",
                2_400_000,
                RecoveryChance::High,
                Some(1_700_000_300),
            ),
            make_entry(
                "Skripsi_Final.docx",
                r"\Users\Budi\Documents\Kuliah\Skripsi_Final.docx",
                1_500_000,
                RecoveryChance::High,
                Some(1_700_000_200),
            ),
            make_entry(
                "IMG_2026_Liburan.jpg",
                r"\Users\Budi\Pictures\IMG_2026_Liburan.jpg",
                4_200_000,
                RecoveryChance::High,
                Some(1_700_000_250),
            ),
        ];

        apply_relevance_and_sort(&mut entries);

        assert!(!entries[0].is_system_noise);
        assert_eq!(entries[0].name, "IMG_2026_Liburan.jpg");
        assert_eq!(entries[1].name, "Skripsi_Final.docx");
        assert_eq!(entries[2].name, "$R4K9X2.jpg");
        assert!(!entries[2].is_system_noise);
        assert_eq!(entries[3].name, "config.json");
        assert!(!entries[3].is_system_noise);
        assert_eq!(entries[4].name, "telemetry.log");
        assert!(entries[4].is_system_noise);
    }

    #[test]
    fn document_category_excludes_technical_noise_extensions() {
        assert_eq!(FileCategory::from_extension("docx"), FileCategory::Documents);
        assert_eq!(FileCategory::from_extension("pdf"), FileCategory::Documents);
        assert_eq!(FileCategory::from_extension("pptx"), FileCategory::Documents);
        assert_eq!(FileCategory::from_extension("xlsx"), FileCategory::Documents);
        assert_eq!(FileCategory::from_extension("json"), FileCategory::Other);
        assert_eq!(FileCategory::from_extension("log"), FileCategory::Other);
        assert_eq!(FileCategory::from_extension("xml"), FileCategory::Other);
        assert_eq!(FileCategory::from_extension("ico"), FileCategory::Other);
        assert_eq!(FileCategory::from_extension("cab"), FileCategory::Other);
    }
}
