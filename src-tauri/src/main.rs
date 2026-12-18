#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Safety fallback: release builds already embed a `requireAdministrator` Windows UAC manifest,
    // and this runtime guard guarantees automatic elevation if ever launched non-elevated.
    #[cfg(all(windows, not(debug_assertions)))]
    if !recovery_core::is_running_as_admin() {
        let _ = recovery_core::relaunch_as_admin();
        return;
    }

    revivedisk_lib::run()
}
