//! Protocollo remoto DropLink, versione 2.
//!
//! La fonte è `docs/protocollo-remoto.md`: i paragrafi citati (§) sono i suoi.
//! Core e relay prendono da qui messaggi, firma, link e formato dello stream.

mod hello;
mod input;
mod msg;
pub mod stream;

pub use hello::{hello_message, lan_cert_message, relay_host};
pub use input::{normalize_code, parse_share_input, share_link, ShareRef};
pub use msg::{ClientMsg, ErrorCode, FileInfo, RelayMsg, Session};

/// Versione del protocollo (§5.1).
pub const VERSION: u32 = 2;

/// Relay usato quando l'app non ne indica uno (§4.3).
pub const DEFAULT_RELAY: &str = "https://share.droplnk.app";

/// Limiti e tempi (§11). I tempi sono in secondi.
pub mod limits {
    pub const CODE_LEN: usize = 6;
    pub const NODE_ID_LEN: usize = 64;
    pub const MAX_MESSAGE_BYTES: usize = 1 << 20;
    pub const MAX_FILES: usize = 500;
    pub const MAX_ADDRESSES: usize = 32;
    pub const MAX_ADDRESS_LEN: usize = 64;
    pub const MAX_NAME_LEN: usize = 1024;
    pub const MAX_TOKEN_LEN: usize = 256;
    pub const HELLO_TIMEOUT: u64 = 10;
    pub const PING_INTERVAL: u64 = 30;
    pub const IDLE_TIMEOUT: u64 = 120;
    pub const ORPHAN_GRACE: u64 = 60;
    pub const SHARE_TTL: u64 = 24 * 3600;
    pub const GONE_TTL: u64 = 300;
    pub const BROWSER_TOKEN_TTL: u64 = 3600;
    pub const PASSWORD_ACK_TIMEOUT: u64 = 5;
    pub const RECONNECT_DELAYS: [u64; 3] = [2, 5, 12];
}
