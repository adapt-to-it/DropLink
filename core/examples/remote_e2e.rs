//! Prova end-to-end del remoto contro un relay (anche locale, `--dev`), dalle stesse
//! funzioni che chiamano le app. Usa DROPLINK_DATA_DIR diversi per mittente e ricevente
//! sulla stessa macchina. Stampa ogni evento del link e della ricezione.
//!
//!   remote_e2e send <relay|""> <file|cartella>...      condivide finché non lo si ferma
//!   remote_e2e recv <relay|""> <codice|link> <dir>     scarica tutto ed esce
//!
//! La password, se serve, sta in DROPLINK_E2E_PASSWORD.
use droplink_core::{api, event_bus};
use std::ffi::{c_char, CStr};
use std::path::PathBuf;
use std::process::exit;

unsafe extern "C" fn on_event(json: *const c_char) {
    let event: serde_json::Value = serde_json::from_slice(CStr::from_ptr(json).to_bytes()).unwrap_or_default();
    let kind = event["type"].as_str().unwrap_or_default();
    if !matches!(kind, "remote_share_state" | "remote_receive_state") {
        return;
    }
    println!("{event}");
    if kind == "remote_receive_state" {
        let event = &event["data"];
        match event["phase"].as_str() {
            Some("done") => exit(event["failed"].as_array().map_or(1, |f| f.len() as i32)),
            Some("error") => exit(1),
            Some("password") if event["error"].is_null() => match std::env::var("DROPLINK_E2E_PASSWORD") {
                // Fuori dal callback: chi emette tiene il lock della ricezione.
                Ok(p) => drop(std::thread::spawn(move || api::remote_receive_password(&p))),
                Err(_) => exit(1),
            },
            Some("password") => exit(1),
            _ => {}
        }
    }
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    anyhow::ensure!(args.len() > 3, "uso: remote_e2e send|recv <relay> ...");
    let (mode, relay) = (args[1].as_str(), args[2].as_str());
    api::start(0)?;
    event_bus::register_callback(on_event);
    match mode {
        "send" => {
            let paths: Vec<PathBuf> = args[3..].iter().map(PathBuf::from).collect();
            if paths.len() == 1 && paths[0].is_file() {
                api::share_file(&paths[0])?;
            } else {
                // L'archivio virtuale si prepara in background (CRC di ogni file).
                api::share_files(&paths, "e2e")?;
                while api::list_shared()?.is_empty() {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
            api::set_share_password(std::env::var("DROPLINK_E2E_PASSWORD").ok())?;
            api::remote_share_start(relay);
        }
        "recv" => api::remote_receive_start(relay, &args[3], args.get(4).map_or(".", String::as_str)),
        _ => anyhow::bail!("modo: send | recv"),
    }
    loop {
        std::thread::park();
    }
}
