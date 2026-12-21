//! Tetti alle connessioni in ingresso e scadenza delle scritture ferme.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::{LazyLock, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// Un client che non legge per questo tempo perde la connessione.
const WRITE_STALL: Duration = Duration::from_secs(120);
// I test e i benchmark aprono molte connessioni dallo stesso indirizzo.
const QUIC_PER_IP: u32 = if cfg!(any(test, feature = "dev-tuning")) { 64 } else { 8 };

pub static HTTP: LazyLock<ConnLimiter> = LazyLock::new(|| ConnLimiter::new(32, 256));
/// QUIC LAN e HTTP/3 condividono il tetto: ogni connessione riserva la stessa memoria.
pub static QUIC: LazyLock<ConnLimiter> = LazyLock::new(|| ConnLimiter::new(QUIC_PER_IP, 64));

pub struct ConnLimiter {
    open: Mutex<HashMap<IpAddr, u32>>,
    per_ip: u32,
    total: u32,
}

/// Libera il posto quando la connessione termina.
pub struct ConnPermit(&'static ConnLimiter, IpAddr);

impl ConnLimiter {
    pub fn new(per_ip: u32, total: u32) -> Self {
        Self { open: Mutex::default(), per_ip, total }
    }

    pub fn acquire(&'static self, ip: IpAddr) -> Option<ConnPermit> {
        let ip = ip.to_canonical();
        let mut open = self.open.lock().unwrap();
        if open.values().sum::<u32>() >= self.total || open.get(&ip).is_some_and(|n| *n >= self.per_ip) {
            return None;
        }
        *open.entry(ip).or_default() += 1;
        Some(ConnPermit(self, ip))
    }
}

impl Drop for ConnPermit {
    fn drop(&mut self) {
        let mut open = self.0.open.lock().unwrap();
        if let Some(n) = open.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                open.remove(&self.1);
            }
        }
    }
}

/// Ammette una connessione QUIC in ingresso: solo reti locali e sotto il tetto.
pub fn admit_quic(incoming: &quinn::Incoming) -> Option<ConnPermit> {
    let ip = incoming.remote_address().ip();
    crate::network::addr_filter::is_local_network(ip, incoming.local_ip()).then(|| QUIC.acquire(ip))?
}

/// Stream che fallisce con `TimedOut` se una scrittura resta ferma per `WRITE_STALL`.
pub struct WriteStall<S> {
    io: S,
    sleep: Pin<Box<tokio::time::Sleep>>,
    armed: bool,
}

impl<S> WriteStall<S> {
    pub fn new(io: S) -> Self {
        Self { io, sleep: Box::pin(tokio::time::sleep(WRITE_STALL)), armed: false }
    }

    /// Avvia la scadenza alla prima scrittura in attesa, la azzera a ogni scrittura riuscita.
    fn watch<T>(&mut self, cx: &mut Context<'_>, res: Poll<io::Result<T>>) -> Poll<io::Result<T>> {
        if res.is_ready() {
            self.armed = false;
            return res;
        }
        if !std::mem::replace(&mut self.armed, true) {
            self.sleep.as_mut().reset(tokio::time::Instant::now() + WRITE_STALL);
        }
        self.sleep.as_mut().poll(cx).map(|()| Err(io::ErrorKind::TimedOut.into()))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for WriteStall<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for WriteStall<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let res = Pin::new(&mut self.io).poll_write(cx, buf);
        self.watch(cx, res)
    }
    fn poll_write_vectored(mut self: Pin<&mut Self>, cx: &mut Context<'_>, bufs: &[io::IoSlice<'_>]) -> Poll<io::Result<usize>> {
        let res = Pin::new(&mut self.io).poll_write_vectored(cx, bufs);
        self.watch(cx, res)
    }
    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[test]
    fn tetto_per_indirizzo_e_totale() {
        let lim: &'static ConnLimiter = Box::leak(Box::new(ConnLimiter::new(2, 3)));
        let (a, b): (IpAddr, IpAddr) = ("10.0.0.1".parse().unwrap(), "10.0.0.2".parse().unwrap());
        let (p1, _p2) = (lim.acquire(a).unwrap(), lim.acquire(a).unwrap());
        assert!(lim.acquire(a).is_none(), "terza connessione dallo stesso indirizzo");
        let _p3 = lim.acquire(b).unwrap();
        assert!(lim.acquire(b).is_none(), "tetto totale");
        drop(p1);
        assert!(lim.acquire(b).is_some(), "il posto torna libero alla chiusura");
    }

    #[tokio::test(start_paused = true)]
    async fn scrittura_ferma_scade() {
        let (tx, _rx) = tokio::io::duplex(16);
        let mut tx = WriteStall::new(tx);
        let err = tx.write_all(&[0u8; 64]).await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    }
}
