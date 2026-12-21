use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceStatus {
    Available,
    Busy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub os: OsType,
    pub ip: String,
    pub port: u16,
    pub version: String,
    pub status: DeviceStatus,
    /// Timestamp of last mDNS resolve event — used for stale device filtering.
    /// Skipped in serialization (internal use only).
    #[serde(skip)]
    pub last_seen: Option<std::time::Instant>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OsType {
    Mac,
    Windows,
    Linux,
    Ios,
    Android,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub mime: String,
    pub url: String,
    /// Stesso link in HTTPS sul nome `<ip>.<id>.<zone>`, se il certificato LAN è installato.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub https_url: Option<String>,
    pub downloads: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareResult {
    pub url: String,
    pub file_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoreStatus {
    pub running: bool,
    pub port: u16,
    pub uptime_secs: u64,
    pub local_ip: String,
    /// `https://<ip>.<id>.<zone>:<port>` se il certificato LAN è installato; `local_ip` resta il ripiego HTTP.
    pub https_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoreConfig {
    pub port: u16,
    pub display_name: String,
    pub max_upload_size_mb: u64,
    pub enable_https: bool,
    pub web_ui_path: Option<String>,
    #[serde(default = "default_max_concurrent_downloads")]
    pub max_concurrent_downloads: usize,
    #[serde(default = "default_max_concurrent_uploads")]
    pub max_concurrent_uploads: usize,
}

fn default_max_concurrent_downloads() -> usize { 5 }
fn default_max_concurrent_uploads() -> usize { 3 }

// --- AirDrop-style transfer request types ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilePreview {
    pub name: String,
    pub size: u64,
    pub mime: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub file_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferRequest {
    pub request_id: String,
    pub sender_name: String,
    pub sender_ip: String,
    pub sender_port: u16,
    pub files: Vec<FilePreview>,
    pub password_protected: bool,
    #[serde(skip)]
    pub status: TransferRequestStatus,
    #[serde(skip)]
    pub created_at: Option<std::time::Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TransferRequestStatus {
    #[default]
    Pending,
    Accepted,
    Rejected,
    Expired,
}

impl Default for CoreConfig {
    fn default() -> Self {
        Self {
            port: 7878,
            display_name: default_display_name(),
            max_upload_size_mb: 10240, // 10 GB
            enable_https: false,
            web_ui_path: None,
            max_concurrent_downloads: default_max_concurrent_downloads(),
            max_concurrent_uploads: default_max_concurrent_uploads(),
        }
    }
}

/// Returns the OS hostname as a sensible default display name.
/// On macOS strips the `.local` suffix; on Windows uses COMPUTERNAME.
fn default_display_name() -> String {
    #[cfg(target_os = "windows")]
    {
        std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows-PC".to_string())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let mut buf = [0u8; 256];
        let ret = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
        if ret == 0 {
            let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            let raw = String::from_utf8_lossy(&buf[..len]).to_string();
            raw.trim_end_matches(".local").to_string()
        } else {
            "DropLink".to_string()
        }
    }
}
