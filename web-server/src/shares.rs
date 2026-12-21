//! Share attivi, codici chiusi da poco e token del browser (§5.2-§5.5, §7, §10).
//!
//! Solo stato, senza I/O. I tempi usano l'orologio di tokio: i test lo fanno avanzare.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use droplink_proto::limits::{
    BROWSER_TOKEN_TTL, CODE_LEN, GONE_TTL, MAX_ADDRESSES, MAX_ADDRESS_LEN, MAX_FILES, MAX_NAME_LEN,
    ORPHAN_GRACE, SHARE_TTL,
};
use droplink_proto::{normalize_code, ErrorCode, FileInfo, Session};
use iroh::EndpointId;
use rand::{Rng, RngCore};
use sha2::{Digest, Sha256};
use tokio::time::Instant;

use crate::internal::constant_time_eq;

/// Alfabeto del codice (§4.1).
const CODE_CHARSET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

/// `SHA-256(sale ‖ password)`, con un sale casuale per share.
struct Password {
    salt: [u8; 16],
    hash: [u8; 32],
}

pub struct Share {
    pub node_id: EndpointId,
    pub addresses: Vec<String>,
    pub files: Vec<FileInfo>,
    password: Option<Password>,
    /// Token del browser, con l'istante di emissione.
    tokens: HashMap<String, Instant>,
    created: Instant,
    /// Connessione `/ws` a cui lo share è legato.
    conn: u64,
    /// Istante della caduta di `conn` senza `unregister`.
    orphaned: Option<Instant>,
}

pub struct Shares {
    /// Chiave: il codice normalizzato.
    active: HashMap<String, Share>,
    /// Codici chiusi, che rispondono `gone` per `GONE_TTL`.
    gone: HashMap<String, Instant>,
    /// Tetto di share attivi insieme.
    max: usize,
}

impl Password {
    fn new(password: &str) -> Self {
        let mut salt = [0u8; 16];
        rand::rng().fill_bytes(&mut salt);
        Self { salt, hash: digest(&salt, password) }
    }

    fn matches(&self, password: &str) -> bool {
        constant_time_eq(&digest(&self.salt, password), &self.hash)
    }
}

impl Share {
    pub fn has_password(&self) -> bool {
        self.password.is_some()
    }

    /// Vero se un browser con questo token può vedere e scaricare lo share: token emesso da
    /// meno di `BROWSER_TOKEN_TTL`, oppure nessuna password.
    pub fn admits(&self, token: Option<&str>) -> bool {
        if !self.has_password() {
            return true;
        }
        let now = Instant::now();
        token
            .and_then(|t| self.tokens.get(t))
            .is_some_and(|at| within(*at, now, BROWSER_TOKEN_TTL))
    }

    /// Token del browser ancora registrati.
    pub fn token_count(&self) -> usize {
        self.tokens.len()
    }

    /// Vero se lo share non ha superato `SHARE_TTL` dalla creazione e, se è orfano, non ha
    /// superato `ORPHAN_GRACE` dalla caduta.
    fn is_live(&self, now: Instant) -> bool {
        within(self.created, now, SHARE_TTL)
            && self.orphaned.is_none_or(|at| within(at, now, ORPHAN_GRACE))
    }

    /// Lo share è legato a `conn` e non è orfano.
    fn bound_to(&self, conn: u64) -> bool {
        self.conn == conn && self.orphaned.is_none()
    }

    /// Aggiorna lo share ripreso o modificato. Se la password cambia, i token decadono.
    fn update(
        &mut self,
        conn: u64,
        addresses: Vec<String>,
        files: Vec<FileInfo>,
        password: Option<&str>,
    ) {
        self.conn = conn;
        self.orphaned = None;
        self.addresses = addresses;
        self.files = files;
        let same = match (&self.password, password) {
            (Some(current), Some(new)) => current.matches(new),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.password = password.map(Password::new);
            self.tokens.clear();
        }
    }
}

impl Shares {
    pub fn new(max: usize) -> Self {
        Self { active: HashMap::new(), gone: HashMap::new(), max }
    }

    /// Pubblica, riprende o aggiorna lo share di `node_id` e lo lega a `conn` (§5.2).
    /// Ritorna il codice. In caso di errore lo stato non cambia.
    pub fn register(
        &mut self,
        conn: u64,
        node_id: EndpointId,
        share_id: Option<&str>,
        addresses: Vec<String>,
        files: Vec<FileInfo>,
        password: Option<&str>,
    ) -> Result<String, ErrorCode> {
        check_request(&addresses, &files)?;
        check_password(password)?;
        let now = Instant::now();
        let wanted = share_id.and_then(normalize_code);
        let current = self
            .active
            .iter()
            .find(|(_, s)| s.node_id == node_id && s.is_live(now))
            .map(|(code, _)| code.clone());

        if let Some(code) = current.as_ref().filter(|code| wanted.as_deref() == Some(code.as_str())) {
            if let Some(share) = self.active.get_mut(code) {
                share.update(conn, addresses, files, password);
            }
            return Ok(code.clone());
        }

        let others = self
            .active
            .iter()
            .filter(|(code, s)| s.is_live(now) && current.as_deref() != Some(code.as_str()))
            .count();
        if others >= self.max {
            return Err(ErrorCode::RelayBusy);
        }
        if let Some(code) = current {
            self.close(code, now);
        }
        let code = self.free_code();
        let share = Share {
            node_id,
            addresses,
            files,
            password: password.map(Password::new),
            tokens: HashMap::new(),
            created: now,
            conn,
            orphaned: None,
        };
        self.active.insert(code.clone(), share);
        Ok(code)
    }

    /// Lo share di un codice, normalizzato qui; `Gone` o `NotFound` se non è attivo.
    pub fn get(&self, code: &str) -> Result<&Share, ErrorCode> {
        let code = normalize_code(code).ok_or(ErrorCode::NotFound)?;
        let now = Instant::now();
        if let Some(share) = self.active.get(&code) {
            return if share.is_live(now) { Ok(share) } else { Err(ErrorCode::Gone) };
        }
        match self.gone.get(&code) {
            Some(at) if within(*at, now, GONE_TTL) => Err(ErrorCode::Gone),
            _ => Err(ErrorCode::NotFound),
        }
    }

    /// Sessione per un ricevente nativo (§5.4).
    pub fn resolve(&self, code: &str, password: Option<&str>) -> Result<Session, ErrorCode> {
        check_password(password)?;
        let share_id = normalize_code(code).ok_or(ErrorCode::NotFound)?;
        let share = self.get(&share_id)?;
        if let Some(stored) = &share.password {
            let password = password.ok_or(ErrorCode::PasswordRequired)?;
            if !stored.matches(password) {
                return Err(ErrorCode::WrongPassword);
            }
        }
        Ok(Session {
            share_id,
            node_id: share.node_id.to_string(),
            addresses: share.addresses.clone(),
            files: share.files.clone(),
        })
    }

    /// Verifica la password dal browser ed emette un token; `None` se lo share è libero.
    pub fn unlock(&mut self, code: &str, password: &str) -> Result<Option<String>, ErrorCode> {
        let code = normalize_code(code).ok_or(ErrorCode::NotFound)?;
        self.get(&code)?;
        let now = Instant::now();
        let share = self.active.get_mut(&code).ok_or(ErrorCode::NotFound)?;
        match &share.password {
            None => Ok(None),
            Some(stored) if stored.matches(password) => {
                let token = new_token();
                share.tokens.insert(token.clone(), now);
                Ok(Some(token))
            }
            Some(_) => Err(ErrorCode::WrongPassword),
        }
    }

    /// Chiude lo share legato a `conn` (§5.3); `NoShare` se non ne ha uno.
    pub fn unregister(&mut self, conn: u64) -> Result<(), ErrorCode> {
        let now = Instant::now();
        let code = self
            .active
            .iter()
            .find(|(_, s)| s.bound_to(conn) && s.is_live(now))
            .map(|(code, _)| code.clone())
            .ok_or(ErrorCode::NoShare)?;
        self.close(code, now);
        Ok(())
    }

    /// La connessione è caduta: il suo share, se è ancora il suo, resta per `ORPHAN_GRACE` (B8).
    pub fn release(&mut self, conn: u64) {
        let now = Instant::now();
        if let Some(share) = self.active.values_mut().find(|s| s.bound_to(conn)) {
            share.orphaned = Some(now);
        }
    }

    /// Vero se uno share è legato a `conn`.
    pub fn has_share(&self, conn: u64) -> bool {
        let now = Instant::now();
        self.active.values().any(|s| s.bound_to(conn) && s.is_live(now))
    }

    /// Chiude gli share scaduti e dimentica token e codici `gone` scaduti.
    pub fn purge(&mut self) {
        let now = Instant::now();
        let dead: Vec<String> = self
            .active
            .iter()
            .filter(|(_, s)| !s.is_live(now))
            .map(|(code, _)| code.clone())
            .collect();
        for code in dead {
            self.close(code, now);
        }
        self.gone.retain(|_, at| within(*at, now, GONE_TTL));
        for share in self.active.values_mut() {
            share.tokens.retain(|_, at| within(*at, now, BROWSER_TOKEN_TTL));
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Share> {
        self.active.values()
    }

    /// Toglie lo share dagli attivi e ne ricorda il codice come chiuso.
    fn close(&mut self, code: String, now: Instant) {
        self.active.remove(&code);
        self.gone.insert(code, now);
    }

    /// Codice casuale che non è né attivo né chiuso da poco.
    fn free_code(&self) -> String {
        loop {
            let code = random_code();
            if !self.active.contains_key(&code) && !self.gone.contains_key(&code) {
                return code;
            }
        }
    }
}

/// Vero se `at` è più recente di `ttl` secondi rispetto a `now`.
fn within(at: Instant, now: Instant, ttl: u64) -> bool {
    now.saturating_duration_since(at) < Duration::from_secs(ttl)
}

/// Uno share libero ha la password assente, non vuota (§5.2).
fn check_password(password: Option<&str>) -> Result<(), ErrorCode> {
    if password == Some("") {
        return Err(ErrorCode::InvalidRequest);
    }
    Ok(())
}

/// Limiti di `register` (§5.2, §9): file, indirizzi, nomi e id dei file.
fn check_request(addresses: &[String], files: &[FileInfo]) -> Result<(), ErrorCode> {
    if files.len() > MAX_FILES {
        return Err(ErrorCode::TooManyFiles);
    }
    if addresses.len() > MAX_ADDRESSES || addresses.iter().any(|a| a.len() > MAX_ADDRESS_LEN) {
        return Err(ErrorCode::InvalidRequest);
    }
    let mut ids = HashSet::new();
    for file in files {
        let valid_id = (1..=64).contains(&file.id.len())
            && file.id.bytes().all(|b| b.is_ascii_hexdigit());
        // Il nome finisce nell'intestazione `Content-Disposition`.
        let valid_name = !file.name.is_empty()
            && file.name.len() <= MAX_NAME_LEN
            && !file.name.contains(char::is_control);
        if !valid_id || !valid_name || !ids.insert(file.id.as_str()) {
            return Err(ErrorCode::InvalidRequest);
        }
    }
    Ok(())
}

/// `SHA-256(sale ‖ password)`.
fn digest(salt: &[u8; 16], password: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(salt);
    hasher.update(password.as_bytes());
    hasher.finalize().into()
}

fn random_code() -> String {
    let mut rng = rand::rng();
    (0..CODE_LEN)
        .map(|_| char::from(CODE_CHARSET[rng.random_range(0..CODE_CHARSET.len())]))
        .collect()
}

/// Token del browser: 32 byte casuali in esadecimale.
fn new_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;

    const ADDRESS: &str = "192.0.2.1:4000";

    fn node() -> EndpointId {
        SecretKey::generate().public()
    }

    fn file(id: &str, name: &str) -> FileInfo {
        FileInfo { id: id.to_string(), name: name.to_string(), size: 1 }
    }

    /// Pubblica lo share di `node` con un file e un indirizzo e ritorna il codice.
    fn publish(
        shares: &mut Shares,
        conn: u64,
        node: EndpointId,
        share_id: Option<&str>,
        password: Option<&str>,
    ) -> String {
        shares
            .register(conn, node, share_id, vec![ADDRESS.to_string()], vec![file("ab", "a.txt")], password)
            
            .expect("registrazione")
    }

    /// `register` con solo gli indirizzi e i file dati, per provare i limiti.
    fn register_with(
        shares: &mut Shares,
        addresses: Vec<String>,
        files: Vec<FileInfo>,
    ) -> Result<String, ErrorCode> {
        shares.register(1, node(), None, addresses, files, None)
    }

    #[tokio::test(start_paused = true)]
    async fn publish_and_resolve() {
        let mut shares = Shares::new(10);
        let n = node();
        let code = publish(&mut shares, 1, n, None, None);
        assert_eq!(code.len(), CODE_LEN);

        let session = shares.resolve(&code.to_lowercase(), None).expect("risoluzione");
        assert_eq!(session.share_id, code);
        assert_eq!(session.node_id, n.to_string());
        assert_eq!(session.addresses, vec![ADDRESS.to_string()]);
        assert_eq!(session.files.len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn resume_keeps_code() {
        let mut shares = Shares::new(10);
        let n = node();
        let code = publish(&mut shares, 1, n, None, None);
        shares.release(1);
        tokio::time::advance(Duration::from_secs(10)).await;

        assert_eq!(publish(&mut shares, 2, n, Some(code.as_str()), None), code);
        assert!(shares.has_share(2));
        assert!(!shares.has_share(1));
        assert!(shares.get(&code).is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn replacement_closes_old_code() {
        let mut shares = Shares::new(10);
        let n = node();
        let old = publish(&mut shares, 1, n, None, None);
        let new = publish(&mut shares, 2, n, None, None);
        assert_ne!(old, new);
        assert!(matches!(shares.get(&old), Err(ErrorCode::Gone)));
        assert!(shares.get(&new).is_ok());

        tokio::time::advance(Duration::from_secs(GONE_TTL + 1)).await;
        assert!(matches!(shares.get(&old), Err(ErrorCode::NotFound)));
    }

    #[tokio::test(start_paused = true)]
    async fn release_of_old_connection_does_not_orphan_resumed_share() {
        let mut shares = Shares::new(10);
        let n = node();
        let code = publish(&mut shares, 1, n, None, None);
        publish(&mut shares, 2, n, Some(code.as_str()), None);
        shares.release(1);
        tokio::time::advance(Duration::from_secs(ORPHAN_GRACE + 60)).await;

        assert!(shares.get(&code).is_ok());
        assert!(shares.has_share(2));
    }

    #[tokio::test(start_paused = true)]
    async fn orphan_resolves_at_59_and_is_gone_at_61() {
        let mut shares = Shares::new(10);
        let code = publish(&mut shares, 1, node(), None, None);
        shares.release(1);

        tokio::time::advance(Duration::from_secs(59)).await;
        assert!(shares.resolve(&code, None).is_ok());

        tokio::time::advance(Duration::from_secs(2)).await;
        assert!(matches!(shares.resolve(&code, None), Err(ErrorCode::Gone)));
    }

    #[tokio::test(start_paused = true)]
    async fn share_expires_after_24_hours() {
        let mut shares = Shares::new(10);
        let code = publish(&mut shares, 1, node(), None, None);

        tokio::time::advance(Duration::from_secs(SHARE_TTL - 1)).await;
        assert!(shares.get(&code).is_ok());

        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(matches!(shares.get(&code), Err(ErrorCode::Gone)));
    }

    #[tokio::test(start_paused = true)]
    async fn password_absent_wrong_and_right() {
        let mut shares = Shares::new(10);
        let code = publish(&mut shares, 1, node(), None, Some("segreto"));
        assert!(matches!(shares.resolve(&code, None), Err(ErrorCode::PasswordRequired)));
        assert!(matches!(
            shares.resolve(&code, Some("sbagliata")),
            Err(ErrorCode::WrongPassword)
        ));
        assert!(shares.resolve(&code, Some("segreto")).is_ok());

        let free = publish(&mut shares, 2, node(), None, None);
        assert!(shares.resolve(&free, None).is_ok());
        assert!(shares.resolve(&free, Some("qualunque")).is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn browser_token_expires_after_an_hour() {
        let mut shares = Shares::new(10);
        let code = publish(&mut shares, 1, node(), None, Some("segreto"));
        assert!(matches!(shares.unlock(&code, "sbagliata"), Err(ErrorCode::WrongPassword)));
        let token = shares.unlock(&code, "segreto").ok().flatten().expect("token");
        assert_eq!(token.len(), 64);

        assert!(!shares.get(&code).expect("share").admits(None));
        assert!(shares.get(&code).expect("share").admits(Some(token.as_str())));

        tokio::time::advance(Duration::from_secs(BROWSER_TOKEN_TTL - 1)).await;
        assert!(shares.get(&code).expect("share").admits(Some(token.as_str())));

        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(!shares.get(&code).expect("share").admits(Some(token.as_str())));
    }

    #[tokio::test(start_paused = true)]
    async fn unlock_on_free_share_returns_none() {
        let mut shares = Shares::new(10);
        let free = publish(&mut shares, 1, node(), None, None);
        assert!(matches!(shares.unlock(&free, "x"), Ok(None)));
        assert!(shares.get(&free).expect("share").admits(None));
    }

    #[tokio::test(start_paused = true)]
    async fn token_survives_same_password_and_dies_on_change() {
        let mut shares = Shares::new(10);
        let n = node();
        let code = publish(&mut shares, 1, n, None, Some("segreto"));
        let token = shares.unlock(&code, "segreto").ok().flatten().expect("token");

        publish(&mut shares, 1, n, Some(code.as_str()), Some("segreto"));
        assert!(shares.get(&code).expect("share").admits(Some(token.as_str())));

        publish(&mut shares, 1, n, Some(code.as_str()), Some("altra"));
        assert!(!shares.get(&code).expect("share").admits(Some(token.as_str())));
        assert!(shares.resolve(&code, Some("altra")).is_ok());

        publish(&mut shares, 1, n, Some(code.as_str()), None);
        assert!(shares.resolve(&code, None).is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn register_limits() {
        let mut shares = Shares::new(100);

        let many_files: Vec<FileInfo> = (0..=MAX_FILES).map(|i| file(&format!("{i:x}"), "f")).collect();
        assert!(matches!(
            register_with(&mut shares, vec![], many_files),
            Err(ErrorCode::TooManyFiles)
        ));
        let max_files: Vec<FileInfo> = (0..MAX_FILES).map(|i| file(&format!("{i:x}"), "f")).collect();
        assert!(register_with(&mut shares, vec![], max_files).is_ok());

        let too_many_addresses = vec![ADDRESS.to_string(); MAX_ADDRESSES + 1];
        assert!(matches!(
            register_with(&mut shares, too_many_addresses, vec![]),
            Err(ErrorCode::InvalidRequest)
        ));
        let max_addresses = vec![ADDRESS.to_string(); MAX_ADDRESSES];
        assert!(register_with(&mut shares, max_addresses, vec![]).is_ok());

        let long_address = vec!["a".repeat(MAX_ADDRESS_LEN + 1)];
        assert!(matches!(
            register_with(&mut shares, long_address, vec![]),
            Err(ErrorCode::InvalidRequest)
        ));
        let max_address = vec!["a".repeat(MAX_ADDRESS_LEN)];
        assert!(register_with(&mut shares, max_address, vec![]).is_ok());

        for name in ["".to_string(), "a\nb".to_string(), "a".repeat(MAX_NAME_LEN + 1)] {
            assert!(matches!(
                register_with(&mut shares, vec![], vec![file("ab", &name)]),
                Err(ErrorCode::InvalidRequest)
            ));
        }
        assert!(register_with(&mut shares, vec![], vec![file("ab", &"a".repeat(MAX_NAME_LEN))]).is_ok());

        for id in ["".to_string(), "g1".to_string(), "a".repeat(65)] {
            assert!(matches!(
                register_with(&mut shares, vec![], vec![file(&id, "f")]),
                Err(ErrorCode::InvalidRequest)
            ));
        }
        assert!(register_with(&mut shares, vec![], vec![file(&"a".repeat(64), "f")]).is_ok());

        let duplicate = vec![file("ab", "a"), file("ab", "b")];
        assert!(matches!(
            register_with(&mut shares, vec![], duplicate),
            Err(ErrorCode::InvalidRequest)
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn relay_busy_with_max_one_still_allows_replacement() {
        let mut shares = Shares::new(1);
        let (a, b) = (node(), node());
        let code = publish(&mut shares, 1, a, None, None);

        assert!(matches!(
            shares.register(2, b, None, vec![], vec![], None),
            Err(ErrorCode::RelayBusy)
        ));
        assert!(shares.get(&code).is_ok());

        assert_eq!(publish(&mut shares, 1, a, Some(code.as_str()), None), code);
        assert_ne!(publish(&mut shares, 1, a, None, None), code);
    }

    #[tokio::test(start_paused = true)]
    async fn unregister_without_share_is_no_share() {
        let mut shares = Shares::new(10);
        assert!(matches!(shares.unregister(1), Err(ErrorCode::NoShare)));

        let code = publish(&mut shares, 1, node(), None, None);
        assert!(shares.unregister(1).is_ok());
        assert!(matches!(shares.get(&code), Err(ErrorCode::Gone)));
        assert!(matches!(shares.unregister(1), Err(ErrorCode::NoShare)));
    }
}
