//! FFI bridge per il discovery gestito da Swift (iOS).
//! Su macOS il discovery è fatto da mdns-sd nel core Rust.
//! Su iOS Swift usa NWBrowser/NWListener e notifica il core via
//! `droplink_on_peer_discovered_with_status` (peer_manager); qui restano
//! solo i setter di contesto (IP locale, instance_id).

use std::ffi::CStr;
use std::os::raw::c_char;
use std::sync::{LazyLock, Mutex};

/// Instance ID del dispositivo corrente (per filtrare se stessi dal discovery).
static OWN_INSTANCE_ID: LazyLock<Mutex<Option<String>>> =
    LazyLock::new(|| Mutex::new(None));

/// Imposta l'IP locale del dispositivo nel core state (chiamato da Swift dopo NWPathMonitor).
pub fn set_local_ip(ip: &str) {
    let state = crate::state::get_state().clone();
    crate::state::block_on_with_qos(async {
        let mut s = state.write().await;
        s.local_ip = ip.to_string();
    });
}

/// Imposta l'instance_id del dispositivo corrente (per filtrare se stessi dal discovery).
pub fn set_own_instance_id(id: &str) {
    let mut own = OWN_INSTANCE_ID.lock().unwrap();
    *own = Some(id.to_string());
}

// ─── C FFI exports ────────────────────────────────────────────────

/// Imposta l'IP locale del dispositivo (chiamato da Swift via NWPathMonitor).
/// Il core usa questo IP per costruire gli URL di condivisione locali.
///
/// # Safety
/// Il puntatore deve essere una C string valida non-null.
#[no_mangle]
pub unsafe extern "C" fn droplink_set_local_ip(ip: *const c_char) -> i32 {
    if ip.is_null() { return -1; }
    let Ok(ip_str) = CStr::from_ptr(ip).to_str() else { return -1 };
    set_local_ip(ip_str);
    0
}

/// Imposta l'instance_id del dispositivo corrente per filtrare se stessi dal discovery.
///
/// # Safety
/// Il puntatore deve essere una C string valida non-null.
#[no_mangle]
pub unsafe extern "C" fn droplink_set_instance_id(id: *const c_char) -> i32 {
    if id.is_null() { return -1; }
    let Ok(id_str) = CStr::from_ptr(id).to_str() else { return -1 };
    set_own_instance_id(id_str);
    0
}
