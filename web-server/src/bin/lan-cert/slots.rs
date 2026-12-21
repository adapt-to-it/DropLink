//! Pool di slot: il nome `*.<slot>.<zone>` appartiene a una chiave alla volta.
//! Riusare i nomi fa contare gli ordini come rinnovi per Let's Encrypt.

use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Lunghezza dello slot: base32 minuscolo `[a-z2-7]`.
pub const SLOT_LEN: usize = 10;
/// Uno slot torna libero quando l'ultimo certificato è scaduto (o l'ultimo uso è) da almeno
/// 7 giorni. Le 2 ore in più coprono la retrodatazione di `not_before` di Let's Encrypt.
pub const FREE_AFTER: i64 = 7 * 86400 + 2 * 3600;
/// Durata di una prenotazione fatta dall'handshake.
pub const RESERVE_FOR: i64 = 600;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Slot {
    /// Fingerprint (hex SHA-256 della SPKI) della chiave che possiede lo slot.
    pub owner: String,
    /// Creazione dello slot (Unix, secondi).
    pub created: i64,
    /// Ultima assegnazione o ultimo ordine ACME iniziato (Unix).
    pub touched: i64,
    /// Scadenza dell'ultimo certificato emesso (Unix).
    pub not_after: Option<i64>,
    /// Sorgente che ha creato lo slot (chiave del rate limit): conta nella quota per sorgente.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
}

/// Slot candidato restituito dall'handshake: non è assegnato e non conta nel tetto.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Reservation {
    pub fp: String,
    /// Scadenza della prenotazione (Unix).
    pub until: i64,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Table {
    /// Slot assegnati: esistono solo dopo un'emissione.
    pub slots: BTreeMap<String, Slot>,
    /// Slot → prenotazione. Il nome può essere uno slot libero o un nome nuovo.
    #[serde(default)]
    pub reservations: BTreeMap<String, Reservation>,
    /// Slot bloccati (`LAN_BLOCKED_SLOTS`): mai prenotati per un'altra chiave.
    #[serde(skip)]
    pub blocked: HashSet<String>,
}

/// hex minuscolo di SHA-256(spki_der).
pub fn fingerprint(spki_der: &[u8]) -> String {
    hex::encode(Sha256::digest(spki_der))
}

/// Nuovo nome di slot casuale: base32 senza padding, minuscolo, `SLOT_LEN` caratteri.
fn random_slot() -> String {
    let mut buf = [0u8; 8];
    rand::rng().fill_bytes(&mut buf);
    let mut name = data_encoding::BASE32_NOPAD.encode(&buf).to_ascii_lowercase();
    name.truncate(SLOT_LEN);
    name
}

impl Table {
    /// File assente → tabella vuota.
    pub fn load(path: &Path) -> anyhow::Result<Table> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Table::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// Scrittura atomica (file temporaneo + rename), permessi 0600.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let mut tmp_os = path.as_os_str().to_owned();
        tmp_os.push(".tmp");
        let tmp = PathBuf::from(tmp_os);
        let json = serde_json::to_vec_pretty(self)?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(&json)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Slot assegnato a `fp` e non ancora libero, altrimenti slot prenotato da `fp` e non scaduto.
    pub fn held(&self, fp: &str, now: i64) -> Option<String> {
        if let Some((name, _)) = self
            .slots
            .iter()
            .find(|(_, s)| s.owner == fp && !Table::is_free(s, now))
        {
            return Some(name.clone());
        }
        self.reservations
            .iter()
            .find(|(_, r)| r.fp == fp && now < r.until)
            .map(|(name, _)| name.clone())
    }

    pub fn is_free(slot: &Slot, now: i64) -> bool {
        now - slot.touched.max(slot.not_after.unwrap_or(0)) >= FREE_AFTER
    }

    /// Per una chiave senza slot né prenotazione. Prenota per `RESERVE_FOR` il primo slot
    /// libero e non prenotato; se non c'è, un nome nuovo (solo con `new_allowed`).
    pub fn reserve(&mut self, fp: &str, now: i64, new_allowed: bool) -> Option<String> {
        self.reservations.retain(|_, r| now < r.until);
        let free = self
            .slots
            .iter()
            .find(|(name, s)| {
                Table::is_free(s, now) && !self.reservations.contains_key(*name) && !self.blocked.contains(*name)
            })
            .map(|(name, _)| name.clone());
        let name = match free {
            Some(name) => name,
            None if new_allowed => loop {
                let candidate = random_slot();
                if !self.slots.contains_key(&candidate)
                    && !self.reservations.contains_key(&candidate)
                {
                    break candidate;
                }
            },
            None => return None,
        };
        self.reservations.insert(
            name.clone(),
            Reservation {
                fp: fp.to_string(),
                until: now + RESERVE_FOR,
            },
        );
        Some(name)
    }

    /// All'inizio di un ordine: `touched = now` se lo slot è assegnato a `fp`, prolunga la
    /// prenotazione se è sua. `false` se `fp` non tiene lo slot.
    pub fn touch(&mut self, fp: &str, slot: &str, now: i64) -> bool {
        if let Some(s) = self.slots.get_mut(slot) {
            if s.owner == fp && !Table::is_free(s, now) {
                s.touched = now;
                return true;
            }
        }
        if let Some(r) = self.reservations.get_mut(slot) {
            if r.fp == fp && now < r.until {
                r.until = now + RESERVE_FOR;
                return true;
            }
        }
        false
    }

    /// Emissione riuscita o dall'esito incerto: assegna lo slot a `fp` e toglie la prenotazione.
    /// Restituisce l'evento di audit: `assign` (slot nuovo), `reassign` (altro proprietario), `renew`.
    pub fn commit(&mut self, fp: &str, slot: &str, now: i64, not_after: i64) -> &'static str {
        self.reservations.remove(slot);
        let event = match self.slots.get(slot) {
            None => "assign",
            Some(s) if s.owner == fp => "renew",
            Some(_) => "reassign",
        };
        let entry = self.slots.entry(slot.to_string()).or_insert_with(|| Slot {
            owner: fp.to_string(),
            created: now,
            touched: now,
            not_after: None,
            source: String::new(),
        });
        entry.owner = fp.to_string();
        entry.touched = now;
        entry.not_after = Some(not_after);
        event
    }

    /// Slot creati da `since` in poi.
    pub fn created_since(&self, since: i64) -> usize {
        self.slots.values().filter(|s| s.created >= since).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000_000_000;
    const NOT_AFTER: i64 = NOW + 90 * 86400;
    const FREE: &str = "aaaaaaaaaa";

    /// Tabella con un solo slot libero da molto tempo.
    fn table_with_free_slot() -> Table {
        let mut t = Table::default();
        t.slots.insert(
            FREE.to_string(),
            Slot {
                owner: "z".to_string(),
                created: 0,
                source: String::new(),
                touched: 0,
                not_after: None,
            },
        );
        t
    }

    #[test]
    fn held_returns_reserved_slot() {
        let mut t = Table::default();
        let slot = t.reserve("a", NOW, true).unwrap();
        assert_eq!(t.held("a", NOW), Some(slot.clone()));
        assert_eq!(t.held("a", NOW), Some(slot));
        assert!(t.slots.is_empty());
        assert_eq!(t.created_since(0), 0);
    }

    #[test]
    fn other_key_gets_other_candidate_until_expiry() {
        let mut t = table_with_free_slot();
        assert_eq!(t.reserve("a", NOW, true), Some(FREE.to_string()));
        let other = t.reserve("b", NOW, true).unwrap();
        assert_ne!(other, FREE);
        assert_eq!(
            t.reserve("b", NOW + RESERVE_FOR, true),
            Some(FREE.to_string())
        );
    }

    #[test]
    fn commit_assigns_new_slot_and_reassigns_free_one() {
        let mut t = Table::default();
        assert_eq!(t.commit("a", "bbbbbbbbbb", NOW, NOT_AFTER), "assign");
        assert_eq!(t.created_since(0), 1);

        let mut t = table_with_free_slot();
        assert_eq!(t.commit("b", FREE, NOW, NOT_AFTER), "reassign");
        assert_eq!(t.slots[FREE].owner, "b");
    }

    #[test]
    fn slot_reusable_only_after_free_after() {
        let mut t = Table::default();
        t.slots.insert(
            FREE.to_string(),
            Slot {
                owner: "a".to_string(),
                created: 0,
                source: String::new(),
                touched: 0,
                not_after: Some(NOW - FREE_AFTER + 1),
            },
        );
        assert_eq!(t.reserve("b", NOW, false), None);

        t.slots.get_mut(FREE).unwrap().not_after = Some(NOW - FREE_AFTER);
        assert_eq!(t.reserve("b", NOW, false), Some(FREE.to_string()));
    }

    #[test]
    fn blocked_free_slot_is_not_reserved() {
        let mut t = table_with_free_slot();
        t.blocked.insert(FREE.to_string());
        assert_ne!(t.reserve("a", NOW, true), Some(FREE.to_string()));
    }

    #[test]
    fn no_free_slot_and_no_new_name_gives_none() {
        let mut t = Table::default();
        assert_eq!(t.reserve("a", NOW, false), None);

        let mut t = table_with_free_slot();
        t.commit("z", FREE, NOW, NOT_AFTER);
        assert_eq!(t.reserve("a", NOW, false), None);
    }

    #[test]
    fn save_load_keeps_reservations() {
        let mut t = Table::default();
        let slot = t.reserve("a", NOW, true).unwrap();
        let path = std::env::temp_dir().join(format!(
            "lan-cert-slots-test-{}.json",
            std::process::id()
        ));
        t.save(&path).unwrap();
        let loaded = Table::load(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(loaded.reservations, t.reservations);
        assert_eq!(loaded.held("a", NOW), Some(slot));
    }
}
