//! Platform hardware, disk, power, memory, and sleep-prevention probes.

use std::path::Path;

use locus_ai::{HardwareProfile, PowerNote};

/// Returns the Mac's total unified memory and Metal recommended working set size,
/// cached once for the lifetime of the process. Returns `None` on non-macOS platforms
/// or if either probe fails.
pub fn hardware_profile() -> Option<HardwareProfile> {
    #[cfg(target_os = "macos")]
    {
        use std::sync::OnceLock;
        static HARDWARE: OnceLock<Option<HardwareProfile>> = OnceLock::new();
        *HARDWARE.get_or_init(probe_hardware_profile)
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

#[cfg(target_os = "macos")]
fn probe_hardware_profile() -> Option<HardwareProfile> {
    use objc2_metal::{MTLCreateSystemDefaultDevice, MTLDevice as _};

    let mut mem_bytes: u64 = 0;
    let mut size = std::mem::size_of::<u64>();
    // SAFETY: `c"hw.memsize"` is NUL-terminated and `mem_bytes`/`size` are valid mutable pointers
    // matching `hw.memsize`'s 64-bit integer output.
    let rc = unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&mut mem_bytes as *mut u64).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 || mem_bytes == 0 {
        return None;
    }

    let device = MTLCreateSystemDefaultDevice()?;
    let metal_working_set_bytes = device.recommendedMaxWorkingSetSize();
    if metal_working_set_bytes == 0 {
        return None;
    }

    Some(HardwareProfile {
        memory_bytes: mem_bytes,
        metal_working_set_bytes,
    })
}

/// Returns available disk bytes for important usage on the volume containing `path`.
/// Walks up to the nearest existing ancestor directory when `path` does not exist yet.
/// Falls back to `statvfs` (`f_bavail * f_frsize`) if the Foundation resource query fails.
pub fn available_disk_bytes(path: &Path) -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let existing = nearest_existing_dir(path);
        available_disk_bytes_foundation(&existing).or_else(|| available_disk_bytes_statvfs(&existing))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        None
    }
}

#[cfg(target_os = "macos")]
fn nearest_existing_dir(path: &Path) -> std::path::PathBuf {
    let mut cur = path;
    while !cur.exists() {
        match cur.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => cur = parent,
            _ => return std::path::PathBuf::from("/"),
        }
    }
    if cur.is_dir() {
        cur.to_path_buf()
    } else {
        cur.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| std::path::PathBuf::from("/"))
    }
}

#[cfg(target_os = "macos")]
fn available_disk_bytes_foundation(path: &Path) -> Option<u64> {
    use objc2_foundation::{
        NSArray, NSNumber, NSString, NSURL, NSURLVolumeAvailableCapacityForImportantUsageKey,
    };

    let path_str = path.to_str()?;
    let ns_path = NSString::from_str(path_str);
    let url = NSURL::fileURLWithPath(&ns_path);
    // SAFETY: `NSURLVolumeAvailableCapacityForImportantUsageKey` is a Foundation constant.
    let key = unsafe { NSURLVolumeAvailableCapacityForImportantUsageKey };
    let keys = NSArray::from_slice(&[key]);
    let values = url.resourceValuesForKeys_error(&keys).ok()?;
    let raw = values.objectForKey(key)?;
    let num = raw.downcast_ref::<NSNumber>()?;
    let signed = num.longLongValue();
    (signed >= 0).then_some(signed as u64)
}

#[cfg(target_os = "macos")]
fn available_disk_bytes_statvfs(path: &Path) -> Option<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: `c_path` is a valid NUL-terminated path and `stat` is writable.
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), stat.as_mut_ptr()) };
    if rc != 0 {
        return None;
    }
    // SAFETY: `statvfs` returned 0, indicating `stat` is initialized.
    let stat = unsafe { stat.assume_init() };
    let avail = u64::from(stat.f_bavail);
    #[allow(clippy::useless_conversion)]
    let block = u64::try_from(stat.f_frsize).ok()?;
    Some(avail.saturating_mul(block))
}

/// Marks `path` (e.g. `models/`) as excluded from Time Machine backups (best effort).
pub fn exclude_from_backup(path: &Path) {
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::{NSNumber, NSString, NSURL, NSURLIsExcludedFromBackupKey};

        let Some(path_str) = path.to_str() else {
            return;
        };
        let ns_path = NSString::from_str(path_str);
        let url = NSURL::fileURLWithPath(&ns_path);
        let excluded = NSNumber::new_bool(true);
        // SAFETY: `NSURLIsExcludedFromBackupKey` is a Foundation constant expecting an `NSNumber` bool.
        let key = unsafe { NSURLIsExcludedFromBackupKey };
        let _ = unsafe { url.setResourceValue_forKey_error(Some(&excluded), key) };
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
    }
}

/// Returns the current macOS power note.
///
/// Low Power Mode takes precedence over battery power per Section 1.6.
/// Returns `None` when on AC power, on desktop Macs, or on non-macOS platforms.
pub fn power_note() -> Option<PowerNote> {
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::NSProcessInfo;

        let info = NSProcessInfo::processInfo();
        if info.isLowPowerModeEnabled() {
            return Some(PowerNote::LowPowerMode);
        }
        if is_on_battery_power() {
            return Some(PowerNote::OnBattery);
        }
        None
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

#[cfg(target_os = "macos")]
fn is_on_battery_power() -> bool {
    use core_foundation::base::{CFRelease, TCFType};
    use core_foundation::string::{CFString, CFStringRef};
    use std::ffi::c_void;

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPSCopyPowerSourcesInfo() -> *const c_void;
        fn IOPSGetProvidingPowerSourceType(snapshot: *const c_void) -> CFStringRef;
    }

    struct SnapshotGuard(*const c_void);
    impl Drop for SnapshotGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `IOPSCopyPowerSourcesInfo` follows the Core Foundation Create rule.
                unsafe { CFRelease(self.0) };
            }
        }
    }

    // SAFETY: `IOPSCopyPowerSourcesInfo` takes no parameters and returns a retained CFTypeRef or null.
    let raw_snapshot = unsafe { IOPSCopyPowerSourcesInfo() };
    if raw_snapshot.is_null() {
        return false;
    }
    let snapshot = SnapshotGuard(raw_snapshot);

    // SAFETY: `snapshot.0` is a valid non-null power-sources snapshot retained until `snapshot` drops.
    let source_type_ref = unsafe { IOPSGetProvidingPowerSourceType(snapshot.0) };
    if source_type_ref.is_null() {
        return false;
    }
    // SAFETY: `IOPSGetProvidingPowerSourceType` follows the Get rule (do not release).
    let source_type = unsafe { CFString::wrap_under_get_rule(source_type_ref) };
    source_type == "Battery Power"
}

/// Returns resident memory (`ri_resident_size`) for `pid` using `proc_pid_rusage(RUSAGE_INFO_V4)`.
/// Never uses `ri_phys_footprint`, which under-reports memory-mapped model weights.
pub fn pid_resident_bytes(pid: u32) -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let pid_i32 = i32::try_from(pid).ok()?;
        let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
        // SAFETY: `info` points to a valid zeroed `rusage_info_v4` matching `RUSAGE_INFO_V4`.
        let rc = unsafe {
            libc::proc_pid_rusage(
                pid_i32,
                libc::RUSAGE_INFO_V4,
                info.as_mut_ptr().cast::<libc::rusage_info_t>(),
            )
        };
        if rc != 0 {
            return None;
        }
        // SAFETY: `proc_pid_rusage` returned 0, indicating `info` is initialized.
        let info = unsafe { info.assume_init() };
        Some(info.ri_resident_size)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pid;
        None
    }
}

/// Prevents macOS idle sleep and automatic termination while held
/// (during multi-GB downloads or active screening batches).
pub struct ActivityGuard {
    #[cfg(target_os = "macos")]
    end_fn: Option<Box<dyn FnOnce()>>,
    #[cfg(not(target_os = "macos"))]
    _private: (),
}

impl ActivityGuard {
    pub fn begin(reason: &str) -> Self {
        #[cfg(target_os = "macos")]
        {
            use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

            let info = NSProcessInfo::processInfo();
            let options = NSActivityOptions::IdleSystemSleepDisabled
                | NSActivityOptions::AutomaticTerminationDisabled;
            let ns_reason = NSString::from_str(reason);
            let token = info.beginActivityWithOptions_reason(options, &ns_reason);
            Self {
                end_fn: Some(Box::new(move || {
                    let info = NSProcessInfo::processInfo();
                    // SAFETY: `token` was returned by `beginActivityWithOptions_reason` on `NSProcessInfo`.
                    unsafe { info.endActivity(&token) };
                })),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = reason;
            Self { _private: () }
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for ActivityGuard {
    fn drop(&mut self) {
        if let Some(end) = self.end_fn.take() {
            end();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_hardware_and_disk_probes_return_values() {
        let hw = hardware_profile().expect("hardware_profile should succeed on macOS");
        assert!(hw.memory_bytes > 0);
        assert!(hw.metal_working_set_bytes > 0);

        // Cached value stays identical on subsequent calls.
        assert_eq!(hardware_profile(), Some(hw));

        let free = available_disk_bytes(Path::new("/"))
            .expect("available_disk_bytes should succeed on /");
        assert!(free > 0);

        let rss = pid_resident_bytes(std::process::id())
            .expect("pid_resident_bytes should succeed for current process");
        assert!(rss > 0);

        let _guard = ActivityGuard::begin("Locus unit test");
    }
}
