//! Canale 4, QUIC `droplink/stream/1` (§8): solo il formato dei byte, senza I/O.

pub const ALPN: &[u8] = b"droplink/stream/1";

/// `end` che vuol dire «fino alla fine del file».
pub const END_OPEN: u64 = u64::MAX;

pub const MAX_ID_LEN: usize = 64;

/// Lunghezza massima di una richiesta codificata.
pub const MAX_REQUEST_LEN: usize = 1 + MAX_ID_LEN + 16;

pub const HEADER_LEN: usize = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Status {
    Ok = 0,
    NotShared = 1,
    BadRange = 2,
}

/// Richiesta: `[u8 len][id][u64 BE offset][u64 BE end]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub id: String,
    pub offset: u64,
    pub end: u64,
}

impl Request {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(1 + self.id.len() + 16);
        out.push(self.id.len() as u8);
        out.extend_from_slice(self.id.as_bytes());
        out.extend_from_slice(&self.offset.to_be_bytes());
        out.extend_from_slice(&self.end.to_be_bytes());
        out
    }

    /// `None` se i byte non sono una richiesta intera e valida.
    pub fn decode(bytes: &[u8]) -> Option<Request> {
        let (&len, rest) = bytes.split_first()?;
        let len = len as usize;
        if len == 0 || len > MAX_ID_LEN || bytes.len() != 1 + len + 16 {
            return None;
        }
        let (id, tail) = rest.split_at(len);
        if !id.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        let offset = u64::from_be_bytes(tail[..8].try_into().ok()?);
        let end = u64::from_be_bytes(tail[8..16].try_into().ok()?);
        Some(Request {
            id: std::str::from_utf8(id).ok()?.to_owned(),
            offset,
            end,
        })
    }

    /// Intervallo `[inizio, fine)` da servire su un file di `size` byte.
    pub fn range(&self, size: u64) -> Result<(u64, u64), Status> {
        if self.offset > size || self.end < self.offset {
            return Err(Status::BadRange);
        }
        Ok((self.offset, self.end.min(size)))
    }
}

/// Intestazione della risposta: `[u8 status][u64 BE size]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub status: Status,
    pub size: u64,
}

impl Header {
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut out = [0u8; HEADER_LEN];
        out[0] = self.status as u8;
        out[1..].copy_from_slice(&self.size.to_be_bytes());
        out
    }

    /// `None` se lo status è sconosciuto.
    pub fn decode(bytes: &[u8; HEADER_LEN]) -> Option<Header> {
        let status = match bytes[0] {
            0 => Status::Ok,
            1 => Status::NotShared,
            2 => Status::BadRange,
            _ => return None,
        };
        let size = u64::from_be_bytes(bytes[1..].try_into().ok()?);
        Some(Header { status, size })
    }
}
