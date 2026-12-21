//! Firme ed25519 del protocollo remoto, condivise dal relay e da `lan-cert`.

use droplink_proto::VERSION;
use iroh::{EndpointId, Signature};

/// `true` se `sig`, in esadecimale, è la firma di `key` su `message`.
pub fn signed(key: &EndpointId, message: &str, sig: &str) -> bool {
    hex::decode(sig)
        .ok()
        .and_then(|bytes| <[u8; 64]>::try_from(bytes).ok())
        .is_some_and(|bytes| key.verify(message.as_bytes(), &Signature::from_bytes(&bytes)).is_ok())
}

/// Nascita scritta in un token emesso da `relay` per `node_id` (§6); `None` se il token non è suo.
pub fn token_born(relay: &EndpointId, node_id: &EndpointId, token: &str) -> Option<u64> {
    let (born, sig) = token.split_once('.')?;
    let born = born.parse().ok()?;
    signed(relay, &derp_message(node_id, born), sig).then_some(born)
}

/// Testo che il relay firma nel token.
pub fn derp_message(node_id: &EndpointId, born: u64) -> String {
    format!("droplink-remote/{VERSION} derp:{node_id}:{born}")
}
