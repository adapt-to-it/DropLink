use std::ffi::CString;
use std::os::raw::c_char;
use std::thread;
use std::time::Duration;

extern "C" {
    fn droplink_on_network_hint(p: *const c_char) -> *mut c_char;
    fn droplink_free_string(p: *mut c_char);
}

pub fn start() {
    thread::spawn(listener_thread);
}

fn listener_thread() {
    let mut last_sig = String::new();
    loop {
        // Signature da stato OS fresco, NON da api::get_network_info(): quel
        // path legge lo snapshot dell'orchestrator, che si aggiorna solo su
        // hint — derivarne la firma congelerebbe la detection dopo il primo
        // hint (loop circolare, WIN-01).
        let ip = fresh_local_ip().unwrap_or_default();
        let ssid = wifi_ssid();
        let sig = format!("{}|{}", ip, ssid);
        if sig != last_sig {
            forward_to_core(&build_hint_json(&ip, &ssid));
            last_sig = sig;
        }
        thread::sleep(Duration::from_millis(2000));
    }
}

/// IPv4 locale dalla routing table del sistema (nessun pacchetto inviato).
fn fresh_local_ip() -> Option<String> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    Some(sock.local_addr().ok()?.ip().to_string())
}

#[cfg(target_os = "windows")]
fn wifi_ssid() -> String {
    if let Ok(output) = netsh(&["wlan", "show", "interfaces"]) {
        for line in output.lines() {
            let trimmed = line.trim();
            // Match "SSID" but not "BSSID"
            if trimmed.starts_with("SSID") && !trimmed.starts_with("BSSID") {
                if let Some(val) = trimmed.split(':').nth(1) {
                    return val.trim().to_string();
                }
            }
        }
    }
    String::new()
}

/// Primo indirizzo IPv6 link-local (`fe80::/10`) del sistema. Senza questo
/// campo nell'hint il detector NDP del core resta sempre skippato (AP-07).
#[cfg(target_os = "windows")]
fn link_local_ipv6() -> Option<String> {
    let output = netsh(&["interface", "ipv6", "show", "addresses"]).ok()?;
    for token in output.split_whitespace() {
        if token.starts_with("fe80:") {
            // Strip dello zone index ("%5") — Ipv6Addr::parse non lo accetta.
            let addr = token.split('%').next().unwrap_or(token);
            if addr.parse::<std::net::Ipv6Addr>().is_ok() {
                return Some(addr.to_string());
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn netsh(args: &[&str]) -> std::io::Result<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let output = std::process::Command::new("netsh")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// SSID della rete Wi-Fi attiva, da NetworkManager. Vuoto se manca `nmcli`.
#[cfg(target_os = "linux")]
fn wifi_ssid() -> String {
    // `--rescan no`: senza, nmcli avvia una scansione Wi-Fi quando l'elenco è vecchio.
    // LC_ALL=C: il campo `active` vale "yes" in ogni lingua.
    std::process::Command::new("nmcli")
        .args(["-t", "-f", "active,ssid", "dev", "wifi", "list", "--rescan", "no"])
        .env("LC_ALL", "C")
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .find_map(|l| l.strip_prefix("yes:").map(str::to_string))
        })
        .unwrap_or_default()
}

/// Come getConnectionInfo del servizio XPC: senza permesso di posizione ssid() è nil.
#[cfg(target_os = "macos")]
fn wifi_ssid() -> String {
    unsafe { objc2_core_wlan::CWWiFiClient::sharedWiFiClient().interface() }
        .and_then(|i| unsafe { i.ssid() })
        .map(|s| s.to_string())
        .unwrap_or_default()
}

// Su Unix il core trova da solo il link-local con getifaddrs.
#[cfg(not(target_os = "windows"))]
fn link_local_ipv6() -> Option<String> {
    None
}

fn build_hint_json(ip: &str, ssid: &str) -> String {
    // Senza IP la rete è giù: "none" fa emettere al core lo snapshot "nessuna rete" (I1).
    let connection_type = if ip.is_empty() { "none" } else if !ssid.is_empty() { "wifi" } else { "ethernet" };
    let ssid_json = if ssid.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::Value::String(ssid.into())
    };
    serde_json::json!({
        "source": "win32_poll",
        "local_ip": ip,
        "local_ipv6": link_local_ipv6(),
        "ssid": ssid_json,
        "connection_type": connection_type,
    })
    .to_string()
}

fn forward_to_core(json: &str) {
    if let Ok(c) = CString::new(json) {
        unsafe {
            let r = droplink_on_network_hint(c.as_ptr());
            if !r.is_null() {
                droplink_free_string(r);
            }
        }
    }
}
