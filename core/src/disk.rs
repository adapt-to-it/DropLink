//! Disk space utilities.

use std::path::Path;

/// Minimum free space buffer (100 MB). Operations that would leave less than
/// this amount of free space will be rejected.
const MIN_FREE_SPACE: u64 = 100 * 1024 * 1024;

/// Returns available disk space in bytes for the filesystem containing `path`,
/// or `None` if the query fails.
pub fn available_space(path: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        let c_path = path.to_str().and_then(|s| CString::new(s).ok())?;
        unsafe {
            let mut stat: libc::statvfs = std::mem::zeroed();
            if libc::statvfs(c_path.as_ptr(), &mut stat) == 0 {
                Some(stat.f_bavail as u64 * stat.f_frsize as u64)
            } else {
                None
            }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        extern "system" {
            fn GetDiskFreeSpaceExW(
                lpDirectoryName: *const u16,
                lpFreeBytesAvailableToCaller: *mut u64,
                lpTotalNumberOfBytes: *mut u64,
                lpTotalNumberOfFreeBytes: *mut u64,
            ) -> i32;
        }
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut free_bytes: u64 = 0;
        let ok = unsafe {
            GetDiskFreeSpaceExW(wide.as_ptr(), &mut free_bytes, std::ptr::null_mut(), std::ptr::null_mut())
        };
        if ok != 0 { Some(free_bytes) } else { None }
    }
}

/// Checks that the filesystem at `path` has at least `needed + MIN_FREE_SPACE`
/// bytes available. Returns `Ok(())` if sufficient, `Err(message)` otherwise.
pub fn check_space(path: &Path, needed: u64) -> Result<(), String> {
    match available_space(path) {
        Some(avail) => {
            let required = needed.saturating_add(MIN_FREE_SPACE);
            if avail >= required {
                Ok(())
            } else {
                Err(format!(
                    "insufficient disk space: {} MB available, need {} MB (including {} MB buffer)",
                    avail / (1024 * 1024),
                    required / (1024 * 1024),
                    MIN_FREE_SPACE / (1024 * 1024),
                ))
            }
        }
        None => {
            // Cannot determine space — allow the operation to proceed
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_available_space_returns_some() {
        // Should work for temp dir on any system
        let space = available_space(std::env::temp_dir().as_path());
        assert!(space.is_some());
        assert!(space.unwrap() > 0);
    }

    #[test]
    fn test_check_space_ok() {
        // Asking for 0 bytes + buffer should succeed on any non-full disk
        assert!(check_space(std::env::temp_dir().as_path(), 0).is_ok());
    }

    #[test]
    fn test_check_space_too_much() {
        // Asking for u64::MAX should fail
        assert!(check_space(std::env::temp_dir().as_path(), u64::MAX).is_err());
    }

    #[test]
    fn test_available_space_nonexistent_path() {
        let space = available_space(Path::new("/nonexistent/path/abc123"));
        assert!(space.is_none());
    }
}
