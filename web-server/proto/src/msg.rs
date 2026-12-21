//! Messaggi del canale 1, WebSocket `/ws` (§5). JSON con il campo `type`.

use serde::{Deserialize, Serialize};

/// File di uno share. `id` è l'identificativo sul canale 4 (§8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileInfo {
    pub id: String,
    pub name: String,
    pub size: u64,
}

/// Sessione di uno share, come la restituisce `resolved` (§5.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub share_id: String,
    pub node_id: String,
    pub addresses: Vec<String>,
    pub files: Vec<FileInfo>,
}

/// Messaggi dal client al relay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    /// §5.1. `sig`: firma esadecimale di `hello_message`. `token`: l'ultimo `derp_token`
    /// avuto da questo relay, se c'è.
    Hello {
        v: u32,
        node_id: String,
        sig: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<String>,
    },
    /// §5.2. Stato completo dello share: pubblica, riprende o aggiorna.
    Register {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        share_id: Option<String>,
        addresses: Vec<String>,
        files: Vec<FileInfo>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password: Option<String>,
    },
    /// §5.3.
    Unregister,
    /// §5.4.
    Resolve {
        share_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password: Option<String>,
    },
}

/// Messaggi dal relay al client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RelayMsg {
    /// §5.1. `nonce`: 32 byte casuali in esadecimale.
    Challenge { v: u32, nonce: String },
    /// `derp_token`: da presentare al DERP (§6); per il client è opaco.
    Welcome { derp_token: String },
    Registered { share_id: String, share_url: String },
    Resolved(Session),
    Error {
        code: ErrorCode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
}

/// Codici d'errore (§9). Valgono anche nel corpo `{"code": ...}` delle risposte HTTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    UnsupportedVersion,
    AuthFailed,
    InvalidMessage,
    InvalidRequest,
    TooManyFiles,
    RelayBusy,
    RateLimited,
    NotFound,
    Gone,
    PasswordRequired,
    WrongPassword,
    NoShare,
    /// Codice di una versione più recente del relay.
    #[serde(other)]
    Unknown,
}
