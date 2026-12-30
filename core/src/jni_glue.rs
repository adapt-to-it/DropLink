// core/src/jni_glue.rs
// JNI bindings per Android. Espone simboli `Java_app_droplink_corebridge_JniCoreBridge_*`
// che la classe Kotlin chiama via `external fun`.
//
// Convenzioni:
//  - le funzioni Rust ritornano JSON come Java String
//  - per gli eventi, registriamo nel core un callback C che invoca
//    `JniCoreBridge.onCoreEvent(json: String)` sul thread JNI

use crate::{api, build_version, paths, peer_manager};
use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::sys::{jint, jstring};
use jni::{JNIEnv, JavaVM};
use std::ffi::CStr;
use std::path::PathBuf;
use std::sync::OnceLock;

static JVM: OnceLock<JavaVM> = OnceLock::new();
static CALLBACK_REF: OnceLock<GlobalRef> = OnceLock::new();

#[no_mangle]
pub extern "system" fn JNI_OnLoad(vm: JavaVM, _reserved: *mut std::ffi::c_void) -> jint {
    let _ = JVM.set(vm);
    jni::sys::JNI_VERSION_1_6
}

fn jstring_to_string(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(|v| v.into()).unwrap_or_default()
}

fn string_to_jstring(env: &mut JNIEnv, s: &str) -> jstring {
    env.new_string(s)
        .map(|v| v.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

// ─── Lifecycle ─────────────────────────────────────────────────────

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeVersion(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    string_to_jstring(&mut env, build_version::BUILD_VERSION)
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeStart(
    _env: JNIEnv,
    _class: JClass,
    port: jint,
) -> jint {
    match api::start(port as u16) {
        Ok(()) => 0,
        Err(e) => {
            tracing::error!("native start: {e}");
            -1
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeStop(
    _env: JNIEnv,
    _class: JClass,
) {
    let _ = api::stop();
}

// ─── Config & paths ────────────────────────────────────────────────

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeSetDownloadDir(
    mut env: JNIEnv,
    _class: JClass,
    path: JString,
) {
    let s = jstring_to_string(&mut env, &path);
    paths::set_download_dir(Some(PathBuf::from(s)));
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeSetTempDir(
    mut env: JNIEnv,
    _class: JClass,
    path: JString,
) {
    let s = jstring_to_string(&mut env, &path);
    paths::set_temp_dir(Some(PathBuf::from(s)));
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeSetDisplayName(
    mut env: JNIEnv,
    _class: JClass,
    name: JString,
) {
    let s = jstring_to_string(&mut env, &name);
    let _ = api::set_display_name(&s);
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeGetConfig(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let json = match api::get_config() {
        Ok(c) => serde_json::to_string(&c).unwrap_or_else(|_| "{}".into()),
        Err(e) => serde_json::json!({ "error": e.to_string() }).to_string(),
    };
    string_to_jstring(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeUpdateConfig(
    mut env: JNIEnv,
    _class: JClass,
    json: JString,
) -> jint {
    let s = jstring_to_string(&mut env, &json);
    match api::update_config(&s) {
        Ok(_) => 0,
        Err(_) => -1,
    }
}

// ─── Sharing & receiving ───────────────────────────────────────────

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeShareFile(
    mut env: JNIEnv,
    _class: JClass,
    path: JString,
) -> jstring {
    let s = jstring_to_string(&mut env, &path);
    let json = match api::share_file(std::path::Path::new(&s)) {
        Ok(v) => serde_json::to_string(&v).unwrap_or_else(|_| "{}".into()),
        Err(e) => serde_json::json!({ "error": e.to_string() }).to_string(),
    };
    string_to_jstring(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeEnableReceiving(
    mut env: JNIEnv,
    _class: JClass,
    save_path: JString,
) {
    let s = jstring_to_string(&mut env, &save_path);
    let _ = api::enable_receiving(std::path::Path::new(&s));
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeAcceptTransfer(
    mut env: JNIEnv,
    _class: JClass,
    request_id: JString,
    save_dir: JString,
) -> jni::sys::jboolean {
    let s = jstring_to_string(&mut env, &request_id);
    let dir = jstring_to_string(&mut env, &save_dir);
    api::accept_transfer(&s, &dir).is_ok() as jni::sys::jboolean
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativePullDownloadFromPeer(
    mut env: JNIEnv,
    _class: JClass,
    sender_ip: JString,
    sender_port: jint,
    file_id: JString,
    file_name: JString,
    file_size: jni::sys::jlong,
    save_path: JString,
    peer_name: JString,
) -> jint {
    let ip = jstring_to_string(&mut env, &sender_ip);
    let fid = jstring_to_string(&mut env, &file_id);
    let fname = jstring_to_string(&mut env, &file_name);
    let spath = jstring_to_string(&mut env, &save_path);
    let pname = jstring_to_string(&mut env, &peer_name);
    match api::pull_download_from_peer(
        &ip,
        sender_port as u16,
        &fid,
        &fname,
        file_size as u64,
        &spath,
        &pname,
    ) {
        Ok(()) => 0,
        Err(e) => {
            tracing::error!("nativePullDownloadFromPeer: {e}");
            -1
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeRejectTransfer(
    mut env: JNIEnv,
    _class: JClass,
    request_id: JString,
) {
    let s = jstring_to_string(&mut env, &request_id);
    let _ = api::reject_transfer(&s);
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeCancelTransfer(
    mut env: JNIEnv,
    _class: JClass,
    transfer_id: JString,
) {
    let s = jstring_to_string(&mut env, &transfer_id);
    api::cancel_transfer(&s);
}

// ─── Discovery hook ────────────────────────────────────────────────

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeOnPeerDiscovered(
    mut env: JNIEnv,
    _class: JClass,
    id: JString,
    ip: JString,
    port: jint,
    display_name: JString,
    os: JString,
    version: JString,
    instance_id: JString,
    cert_fp: JString,
) {
    let id = jstring_to_string(&mut env, &id);
    let ip = jstring_to_string(&mut env, &ip);
    let dn = jstring_to_string(&mut env, &display_name);
    let os = jstring_to_string(&mut env, &os);
    let v = jstring_to_string(&mut env, &version);
    let inst = jstring_to_string(&mut env, &instance_id);
    let fp = jstring_to_string(&mut env, &cert_fp);

    peer_manager::on_discovered(
        id, ip, port as u16, dn, os, v, inst, fp, None,
    );
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeSetLocalIp(
    mut env: JNIEnv,
    _class: JClass,
    ip: JString,
) {
    let s = jstring_to_string(&mut env, &ip);
    crate::ffi_discovery::set_local_ip(&s);
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeSetSharePassword(
    mut env: JNIEnv,
    _class: JClass,
    password: JString,
) {
    let s = jstring_to_string(&mut env, &password);
    let pw = if s.is_empty() { None } else { Some(s) };
    let _ = crate::api::set_share_password(pw);
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeSetRequirePassword(
    _env: JNIEnv,
    _class: JClass,
    required: jni::sys::jboolean,
) {
    let _ = crate::api::set_require_password(required != 0);
}

// ─── Cert info ─────────────────────────────────────────────────────

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeGetQuicFingerprint<'a>(
    env: JNIEnv<'a>,
    _class: JClass,
) -> JString<'a> {
    let fp = crate::state::get_quic_transport()
        .map(|t| t.fingerprint().to_string())
        .unwrap_or_default();
    env.new_string(fp).unwrap_or_else(|_| env.new_string("").unwrap())
}

// ─── Remote stack ──────────────────────────────────────────────────

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeStopRemote(
    _env: JNIEnv,
    _class: JClass,
) -> jint {
    match crate::api::stop_remote() {
        Ok(()) => 0,
        Err(_) => -1,
    }
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeRemoteStatus<'a>(
    env: JNIEnv<'a>,
    _class: JClass,
) -> JString<'a> {
    let json = match crate::api::get_remote_status() {
        Ok(v) => v.to_string(),
        Err(e) => format!(r#"{{"error":"{}"}}"#, e),
    };
    env.new_string(json).unwrap_or_else(|_| env.new_string("{}").unwrap())
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeRemoteShareStart(
    mut env: JNIEnv,
    _class: JClass,
    relay_url: JString,
) {
    let url = jstring_to_string(&mut env, &relay_url);
    crate::api::remote_share_start(&url);
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeRemoteReceiveStart(
    mut env: JNIEnv,
    _class: JClass,
    relay_url: JString,
    code_or_url: JString,
    save_path: JString,
) {
    let url = jstring_to_string(&mut env, &relay_url);
    let input = jstring_to_string(&mut env, &code_or_url);
    let path = jstring_to_string(&mut env, &save_path);
    crate::api::remote_receive_start(&url, &input, &path);
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeRemoteReceivePassword(
    mut env: JNIEnv,
    _class: JClass,
    password: JString,
) {
    let pw = jstring_to_string(&mut env, &password);
    crate::api::remote_receive_password(&pw);
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeRemoteReceiveRetry(_env: JNIEnv, _class: JClass) {
    crate::api::remote_receive_retry();
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeRemoteReceiveCancel(_env: JNIEnv, _class: JClass) {
    crate::api::remote_receive_cancel();
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativePeerSendStart(
    mut env: JNIEnv,
    _class: JClass,
    peer_ip: JString,
    peer_port: jint,
    files_json: JString,
    sender_name: JString,
    peer_name: JString,
) {
    let ip = jstring_to_string(&mut env, &peer_ip);
    let fj = jstring_to_string(&mut env, &files_json);
    let name = jstring_to_string(&mut env, &sender_name);
    let peer = jstring_to_string(&mut env, &peer_name);
    let files: Vec<crate::types::FilePreview> = serde_json::from_str(&fj).unwrap_or_default();
    crate::api::peer_send_start(&ip, peer_port as u16, files, &name, &peer);
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativePeerSendCancel(_env: JNIEnv, _class: JClass) {
    crate::api::peer_send_cancel();
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeOnNetworkHint<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass,
    json: JString,
) -> JString<'a> {
    let s = jstring_to_string(&mut env, &json);
    let hint: Result<crate::network::hint::NetworkHint, _> = serde_json::from_str(&s);
    let result_json = match hint {
        Ok(h) => {
            let orch = crate::state::network_orchestrator();
            crate::state::get_runtime().spawn(async move { orch.on_hint(h).await; });
            "{\"ok\":true}".to_string()
        }
        Err(e) => format!("{{\"ok\":false,\"error\":\"parse:{}\"}}", e),
    };
    env.new_string(result_json).unwrap_or_else(|_| {
        env.new_string("{\"ok\":false,\"error\":\"jstring\"}").unwrap()
    })
}

// ─── Receiving (additional) ────────────────────────────────────────

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeDisableReceiving(
    _env: JNIEnv,
    _class: JClass,
) -> jint {
    match api::disable_receiving() {
        Ok(()) => 0,
        Err(_) => -1,
    }
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeReceivingStatus(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let json = api::get_receiving_status()
        .map(|v| v.to_string())
        .unwrap_or_else(|_| "{}".to_string());
    string_to_jstring(&mut env, &json)
}

// ─── Sharing (additional) ──────────────────────────────────────────

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeShareFiles(
    mut env: JNIEnv,
    _class: JClass,
    paths_json: JString,
    archive_name: JString,
) -> jstring {
    let paths_str = jstring_to_string(&mut env, &paths_json);
    let archive = jstring_to_string(&mut env, &archive_name);
    let paths: Vec<PathBuf> = serde_json::from_str::<Vec<String>>(&paths_str)
        .unwrap_or_default()
        .into_iter()
        .map(PathBuf::from)
        .collect();
    let json = match api::share_files(&paths, &archive) {
        Ok(()) => "{\"status\":\"compressing\"}".to_string(),
        Err(e) => format!("{{\"error\":\"{}\"}}", e),
    };
    string_to_jstring(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeStopAllSharing(
    _env: JNIEnv,
    _class: JClass,
) {
    let _ = api::stop_all_sharing();
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeListShared(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let json = api::list_shared()
        .ok()
        .and_then(|v| serde_json::to_string(&v).ok())
        .unwrap_or_else(|| "[]".to_string());
    string_to_jstring(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeCompressionStatus(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let json = api::get_compression_status()
        .map(|v| v.to_string())
        .unwrap_or_else(|_| "{}".to_string());
    string_to_jstring(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeCancelCompression(
    _env: JNIEnv,
    _class: JClass,
) {
    let _ = api::cancel_compression();
}

// ─── Transfers (additional) ────────────────────────────────────────

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeGetPendingRequests(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let json = api::get_pending_requests()
        .ok()
        .and_then(|v| serde_json::to_string(&v).ok())
        .unwrap_or_else(|| "[]".to_string());
    string_to_jstring(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeGetTransfers(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let json = serde_json::to_string(&api::get_transfers()).unwrap_or_else(|_| "[]".to_string());
    string_to_jstring(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeCancelAllTransfers(
    _env: JNIEnv,
    _class: JClass,
) {
    api::cancel_all_transfers();
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeClearTransfers(
    _env: JNIEnv,
    _class: JClass,
) {
    api::clear_transfers();
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativePauseLanDownloads(
    _env: JNIEnv,
    _class: JClass,
) {
    api::pause_lan_downloads();
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeResumeLanDownloads(
    _env: JNIEnv,
    _class: JClass,
) {
    api::resume_lan_downloads();
}

// ─── Settings toggles ──────────────────────────────────────────────

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeSetAcceptingPeers(
    _env: JNIEnv,
    _class: JClass,
    accepting: jint,
) {
    let _ = api::set_accepting_peers(accepting != 0);
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeSetZipOnlyWeb(
    _env: JNIEnv,
    _class: JClass,
    enabled: jint,
) {
    let _ = api::set_zip_only_web(enabled != 0);
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeSetInstanceId(
    mut env: JNIEnv,
    _class: JClass,
    id: JString,
) {
    let s = jstring_to_string(&mut env, &id);
    // Self-filter: il filtro vive in `peer_manager::on_discovered` e legge
    // `m.own_instance_id`. Senza la chiamata a peer_manager::set_own_instance_id,
    // il device si vede da solo nella UI come peer (display "localhost" o
    // hostname Android). ffi_discovery tiene una copia per coerenza col path iOS.
    crate::peer_manager::set_own_instance_id(s.clone());
    crate::ffi_discovery::set_own_instance_id(&s);
}

/// Avvia il loop di heartbeat del PeerManager (OP-C ping). Da chiamare una volta
/// dopo `nativeStart` + `nativeSetInstanceId`. Idempotente: chiamate ripetute
/// cancellano e ri-avviano il loop. Necessario perché su Android il browse loop
/// mDNS Rust non gira (discovery delegata a NsdManager Kotlin), quindi il
/// heartbeat NON parte automaticamente come su Mac/Windows via
/// `local-network` feature. Senza questa chiamata, i peer rimangono "fantasma"
/// nello state anche dopo che si sono disconnessi (no fast-remove).
#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeStartPeerHeartbeat(
    _env: JNIEnv,
    _class: JClass,
) {
    let rt = crate::state::get_runtime();
    crate::peer_manager::start_heartbeat_loop(rt);
    tracing::info!("[DropLink Core] PeerManager heartbeat avviato (Android, discovery NsdManager)");
}

// ─── Status / network info ─────────────────────────────────────────

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeStatus(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let json = api::get_status()
        .ok()
        .and_then(|s| serde_json::to_string(&s).ok())
        .unwrap_or_else(|| "{}".to_string());
    string_to_jstring(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeNetworkInfo(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let json = api::get_network_info()
        .map(|v| v.to_string())
        .unwrap_or_else(|_| "{}".to_string());
    string_to_jstring(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeCheckApIsolation(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    // `check_ap_isolation` è gated su feature = "local-network", non abilitata
    // sul build Android. Stub `{}` per compatibilità con il bridge.
    string_to_jstring(&mut env, "{}")
}

// ─── Remote diagnostics ────────────────────────────────────────────

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeLastRemoteTransport(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let json = api::get_last_remote_transport()
        .map(|v| v.to_string())
        .unwrap_or_else(|_| "{}".to_string());
    string_to_jstring(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeRemoteReconnect(
    _env: JNIEnv,
    _class: JClass,
) -> jint {
    api::remote_manual_reconnect().unwrap_or(-1) as jint
}

// ─── Web bundle update ─────────────────────────────────────────────

/// One-shot check+apply del web bundle (WIN-04). `install_dir` è la base dir
/// che contiene `web-override/` (filesDir, lo stesso di DROPLINK_DATA_DIR);
/// null o vuota → default del core. Bloccante: chiamare da Dispatchers.IO.
/// Ritorna il JSON del contratto {ok, updated, version_from, version_to} /
/// {ok:false, code, message}.
#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeWebUpdateCheckAndApply(
    mut env: JNIEnv,
    _class: JClass,
    install_dir: JString,
) -> jstring {
    let dir = jstring_to_string(&mut env, &install_dir);
    let dir = (!dir.is_empty()).then_some(dir);
    let json = api::web_update_check_and_apply(dir.as_deref()).to_string();
    string_to_jstring(&mut env, &json)
}

// ─── Replay events ─────────────────────────────────────────────────

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeReplayEventSnapshot(
    _env: JNIEnv,
    _class: JClass,
) {
    peer_manager::replay_snapshot_to_bus();
}

// ─── Appunti condivisi ─────────────────────────────────────────────

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_nativeClipboard(
    mut env: JNIEnv,
    _class: JClass,
    json: JString,
) -> jstring {
    let request = jstring_to_string(&mut env, &json);
    string_to_jstring(&mut env, &crate::clipboard::command(&request))
}

// ─── Event callback registration ───────────────────────────────────
//
// Salviamo un GlobalRef alla classe JniCoreBridge, poi registriamo nel core un
// callback C che converte il JSON in JString e chiama il metodo Kotlin
// `onCoreEvent(json: String)` via JNIEnv ottenuto da JavaVM::attach_current_thread.

#[no_mangle]
pub extern "system" fn Java_app_droplink_corebridge_JniCoreBridge_registerEventCallback(
    env: JNIEnv,
    obj: JObject,
) {
    if CALLBACK_REF.get().is_some() {
        return;
    }
    let global = match env.new_global_ref(obj) {
        Ok(g) => g,
        Err(e) => {
            tracing::error!("new_global_ref: {e}");
            return;
        }
    };
    let _ = CALLBACK_REF.set(global);
    crate::event_bus::register_callback(jni_event_trampoline);
}

unsafe extern "C" fn jni_event_trampoline(json_ptr: *const std::os::raw::c_char) {
    if json_ptr.is_null() {
        return;
    }
    let json = unsafe { CStr::from_ptr(json_ptr) }
        .to_str()
        .unwrap_or("")
        .to_string();
    if json.is_empty() {
        return;
    }
    let Some(vm) = JVM.get() else { return };
    let Some(callback) = CALLBACK_REF.get() else { return };
    // AND-12: attach permanente — i thread tokio sono long-lived (runtime
    // singleton), quindi l'attach avviene una sola volta per thread e il
    // detach è automatico alla terminazione del thread (TLS del crate jni).
    // Prima si pagava un AttachCurrentThread/DetachCurrentThread per evento.
    let mut env = match vm.attach_current_thread_permanently() {
        Ok(e) => e,
        Err(_) => return,
    };
    let jstr = match env.new_string(&json) {
        Ok(s) => s,
        Err(_) => return,
    };
    let jobj = JObject::from(jstr);
    if env
        .call_method(
            callback.as_obj(),
            "onCoreEvent",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&jobj)],
        )
        .is_err()
    {
        // Senza detach a fine evento, un'eccezione del callback Kotlin
        // resterebbe pending sul thread e avvelenerebbe le chiamate JNI
        // successive: va pulita esplicitamente.
        let _ = env.exception_clear();
    }
    // Il local ref non viene più liberato dal detach del guard: senza delete
    // esplicito si accumulerebbe un ref per evento sul thread attached.
    let _ = env.delete_local_ref(jobj);
}
