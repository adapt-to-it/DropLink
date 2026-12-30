//! Appunti condivisi tra dispositivi abbinati: abbinamento, elenco dei dispositivi, invio e ricezione.
//! Il contenuto degli appunti non va mai nei log. Lettura e scrittura degli appunti stanno nelle app.

use anyhow::Result;
use quinn::{Connection, RecvStream, SendStream};

/// Oltre questa dimensione il contenuto non parte e non si accetta.
pub const MAX_BYTES: usize = 10 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Clip {
    Text(String),
    Png(Vec<u8>),
}

/// Registra chi scrive negli appunti di sistema. Senza, il dispositivo non si abbina e non riceve.
pub fn on_receive(_handler: impl Fn(Clip) + Send + Sync + 'static) {
    todo!()
}

/// Invia ai dispositivi abbinati e attivi che sono in rete. Ritorna subito.
pub fn send(_clip: Clip) {
    todo!()
}

/// `{enabled, pairing: null | {code, name}, devices: [{id, name, enabled}], nearby: [{ip, port, name}]}`.
/// `id` è l'impronta del certificato; `nearby` sono i vicini non ancora abbinati.
pub fn state() -> serde_json::Value {
    todo!()
}

pub fn set_enabled(_on: bool) {
    todo!()
}

pub fn set_device_enabled(_id: &str, _on: bool) {
    todo!()
}

pub fn unpair(_id: &str) {
    todo!()
}

/// Acceso solo con la scheda Appunti aperta: fuori di lì un vicino non può proporre l'abbinamento.
pub fn set_pairing_mode(_on: bool) {
    todo!()
}

/// Avvia l'abbinamento con un vicino. Ritorna subito; l'esito arriva con `ClipboardPairState`.
pub fn pair_start(_ip: &str, _port: u16) {
    todo!()
}

/// Risposta dell'utente al codice mostrato. Senza abbinamento in corso non fa nulla.
pub fn pair_answer(_accept: bool) {
    todo!()
}

pub(crate) async fn handle_pair(_send: SendStream, _recv: RecvStream, _conn: Connection) -> Result<()> {
    todo!()
}

pub(crate) async fn handle_clip(_send: SendStream, _recv: RecvStream, _conn: Connection) -> Result<()> {
    todo!()
}
