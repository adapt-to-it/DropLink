//! Estrazione della chiave di rate limiting dietro Nginx Proxy Manager.
//!
//! `X-Forwarded-For` non è utilizzabile: NPM lo popola con `$proxy_add_x_forwarded_for`,
//! che APPENDE all'header in arrivo invece di sovrascriverlo. Un client può quindi
//! scrivere un IP arbitrario in prima posizione e aggirare il rate limit cambiandolo
//! a ogni richiesta.
//!
//! `X-Real-IP` invece è impostato da NPM con `$remote_addr`, che sovrascrive sempre
//! con l'IP reale della connessione TCP: non è falsificabile dal client.
//!
//! Limite noto: i client dietro lo stesso NAT o CGNAT condividono la chiave, quindi
//! condividono il budget del rate limit. Resta preferibile al contatore globale che
//! c'era prima, ma può produrre falsi positivi su utenti innocenti dietro lo stesso IP.
//!
//! ATTENZIONE: questa garanzia vale solo perché il relay è raggiungibile esclusivamente
//! tramite NPM. Se il relay venisse esposto direttamente a Internet, un client potrebbe
//! impostare `X-Real-IP` a piacere e la chiave tornerebbe falsificabile. Non violare
//! questo vincolo di deploy.

use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;

/// Chiave per client: `X-Real-IP` se valido, altrimenti il peer TCP (richieste che non
/// passano da NPM). IPv6 si riduce al /64: un client controlla in genere l'intero prefisso.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Client(pub IpAddr);

#[axum::async_trait]
impl<S: Sync> FromRequestParts<S> for Client {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        let ip = parts
            .headers
            .get("x-real-ip")
            .and_then(|hv| hv.to_str().ok())
            .and_then(|s| s.parse().ok())
            .or_else(|| parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip()))
            .unwrap_or(Ipv4Addr::UNSPECIFIED.into());
        Ok(Client(match ip {
            IpAddr::V6(v6) => Ipv6Addr::from(u128::from(v6) & !((1u128 << 64) - 1)).into(),
            v4 => v4,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;

    /// Chiave di una richiesta dal peer 10.0.0.1 con queste intestazioni.
    async fn key(headers: &[(&str, &str)]) -> String {
        let mut req = Request::builder().extension(ConnectInfo(SocketAddr::from(([10, 0, 0, 1], 12345))));
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        let mut parts = req.body(()).unwrap().into_parts().0;
        Client::from_request_parts(&mut parts, &()).await.unwrap().0.to_string()
    }

    #[tokio::test]
    async fn ipv6_condivide_la_chiave_nel_slash_64() {
        assert_eq!(key(&[("x-real-ip", "2001:db8:1:2::1")]).await, "2001:db8:1:2::");
        assert_eq!(key(&[("x-real-ip", "2001:db8:1:2:ffff::9")]).await, "2001:db8:1:2::");
    }

    /// `X-Forwarded-For` è falsificabile e non conta mai.
    #[tokio::test]
    async fn x_real_ip_prevale_altrimenti_il_peer() {
        assert_eq!(key(&[("x-forwarded-for", "1.2.3.4"), ("x-real-ip", "203.0.113.7")]).await, "203.0.113.7");
        assert_eq!(key(&[("x-real-ip", "not-an-ip")]).await, "10.0.0.1");
        assert_eq!(key(&[("x-forwarded-for", "1.2.3.4")]).await, "10.0.0.1");
    }
}
