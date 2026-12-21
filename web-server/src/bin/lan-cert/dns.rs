//! DNS autorevole per la sottozona LAN.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, PoisonError};

use hickory_proto::op::{Message, MessageType, ResponseCode};
use hickory_proto::rr::rdata::caa::KeyValue;
use hickory_proto::rr::rdata::{A, AAAA, CAA, NS, SOA, TXT};
use hickory_proto::rr::{Name, RData, Record, RecordType};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};

use crate::Zone;

/// TTL di SOA, NS, A, AAAA e del TXT `_psl`.
const TTL_RECORD: u32 = 300;
/// TTL dei TXT di `_acme-challenge`.
const TTL_TXT: u32 = 60;
/// Dimensione del buffer di ricezione UDP.
const UDP_BUF: usize = 4096;
/// Durata massima di una connessione TCP.
const TCP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Serve DNS su UDP e TCP (prefisso di lunghezza 2 byte) allo stesso indirizzo.
pub async fn serve(addr: SocketAddr, zone: Arc<Zone>) -> anyhow::Result<()> {
    let udp = UdpSocket::bind(addr).await?;
    let tcp = TcpListener::bind(addr).await?;
    tokio::try_join!(serve_udp(udp, zone.clone()), serve_tcp(tcp, zone))?;
    Ok(())
}

async fn serve_udp(socket: UdpSocket, zone: Arc<Zone>) -> anyhow::Result<()> {
    let mut buf = vec![0u8; UDP_BUF];
    loop {
        let (n, peer) = match socket.recv_from(&mut buf).await {
            Ok(received) => received,
            Err(e) => {
                tracing::warn!("dns udp recv: {e}");
                continue;
            }
        };
        if let Some(resp) = answer(&zone, &buf[..n]) {
            if let Err(e) = socket.send_to(&resp, peer).await {
                tracing::warn!("dns udp send a {peer}: {e}");
            }
        }
    }
}

async fn serve_tcp(listener: TcpListener, zone: Arc<Zone>) -> anyhow::Result<()> {
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                let zone = zone.clone();
                tokio::spawn(async move {
                    // Tetto alla durata: le connessioni ferme non restano aperte.
                    let conn = tokio::time::timeout(TCP_TIMEOUT, handle_tcp(stream, &zone));
                    if let Ok(Err(e)) = conn.await {
                        tracing::warn!("dns tcp {peer}: {e}");
                    }
                });
            }
            Err(e) => tracing::warn!("dns tcp accept: {e}"),
        }
    }
}

/// Più query sulla stessa connessione TCP, ciascuna preceduta da una lunghezza di 2 byte.
async fn handle_tcp(mut stream: TcpStream, zone: &Zone) -> anyhow::Result<()> {
    loop {
        let len = match stream.read_u16().await {
            Ok(len) => len,
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        let mut query = vec![0u8; len as usize];
        stream.read_exact(&mut query).await?;
        if let Some(resp) = answer(zone, &query) {
            stream.write_u16(u16::try_from(resp.len())?).await?;
            stream.write_all(&resp).await?;
        }
    }
}

/// Risposta in wire format a una query in wire format. `None` se la query non è decodificabile.
pub fn answer(zone: &Zone, query: &[u8]) -> Option<Vec<u8>> {
    let req = Message::from_vec(query).ok()?;
    // Non rispondere alle risposte: evita i loop di riflessione.
    if req.metadata.message_type == MessageType::Response {
        return None;
    }
    let mut resp = Message::response(req.metadata.id, req.metadata.op_code);
    let Some(question) = req.queries.first() else {
        resp.metadata.response_code = ResponseCode::FormErr;
        return resp.to_vec().ok();
    };
    resp.add_query(question.clone());

    let zone_name = Name::from_ascii(&zone.name).ok()?;
    let qname = question.name().to_lowercase();
    if !zone_name.zone_of(&qname) {
        resp.metadata.response_code = ResponseCode::Refused;
        return resp.to_vec().ok();
    }
    resp.metadata.authoritative = true;

    // Etichette di qname sotto la zona, dalla più a sinistra.
    let depth = qname.iter().count().saturating_sub(zone_name.iter().count());
    let rel: Vec<String> = qname
        .iter()
        .take(depth)
        .map(|label| String::from_utf8_lossy(label).into_owned())
        .collect();

    let soa = soa_record(zone)?;
    match lookup(zone, &qname, &rel, question.query_type())? {
        Lookup::NoName => {
            resp.metadata.response_code = ResponseCode::NXDomain;
            resp.add_authority(soa);
        }
        Lookup::Name(records) if records.is_empty() => {
            resp.add_authority(soa);
        }
        Lookup::Name(records) => {
            resp.add_answers(records);
        }
    }
    resp.to_vec().ok()
}

/// Esito della ricerca di un nome nella zona.
enum Lookup {
    /// Il nome non esiste nella zona: NXDOMAIN.
    NoName,
    /// Il nome esiste; lista vuota = nessun record del tipo richiesto (NODATA).
    Name(Vec<Record>),
}

fn lookup(zone: &Zone, owner: &Name, rel: &[String], qtype: RecordType) -> Option<Lookup> {
    let record = |ttl: u32, rdata: RData| Record::from_rdata(owner.clone(), ttl, rdata);
    // Lo slot è l'ultima etichetta sotto la zona.
    if rel.last().is_some_and(|slot| zone.blocked.contains(slot)) {
        return Some(Lookup::NoName);
    }
    let found = match rel {
        [] => match qtype {
            RecordType::SOA => vec![soa_record(zone)?],
            RecordType::NS => {
                let ns = Name::from_ascii(&zone.ns).ok()?;
                vec![record(TTL_RECORD, RData::NS(NS(ns)))]
            }
            // RFC 8657: solo questo account Let's Encrypt, solo con DNS-01.
            RecordType::CAA => {
                let le = Name::from_ascii("letsencrypt.org").ok()?;
                let params = vec![
                    KeyValue::new("accounturi", zone.account_uri.as_str()),
                    KeyValue::new("validationmethods", "dns-01"),
                ];
                vec![
                    record(TTL_RECORD, RData::CAA(CAA::new_issue(false, Some(le.clone()), params.clone()))),
                    record(TTL_RECORD, RData::CAA(CAA::new_issuewild(false, Some(le), params))),
                ]
            }
            _ => vec![],
        },
        [label] if label.as_str() == "_psl" && !zone.psl.is_empty() => match qtype {
            RecordType::TXT => vec![record(TTL_RECORD, RData::TXT(TXT::new(vec![zone.psl.clone()])))],
            _ => vec![],
        },
        [id] if valid_id(id) => vec![],
        [label, id] if valid_id(id) && label.as_str() == "_acme-challenge" => {
            let txt = zone.txt.lock().unwrap_or_else(PoisonError::into_inner).get(id).cloned();
            match (qtype, txt) {
                (RecordType::TXT, Some(value)) => {
                    vec![record(TTL_TXT, RData::TXT(TXT::new(vec![value])))]
                }
                _ => vec![],
            }
        }
        [label, id] if valid_id(id) => match ip_label(label) {
            Some(ip) if has_name(ip) => match (ip, qtype) {
                (IpAddr::V4(ip), RecordType::A) => vec![record(TTL_RECORD, RData::A(A(ip)))],
                (IpAddr::V6(ip), RecordType::AAAA) => {
                    vec![record(TTL_RECORD, RData::AAAA(AAAA(ip)))]
                }
                _ => vec![],
            },
            _ => return Some(Lookup::NoName),
        },
        _ => return Some(Lookup::NoName),
    };
    Some(Lookup::Name(found))
}

fn soa_record(zone: &Zone) -> Option<Record> {
    let apex = Name::from_ascii(&zone.name).ok()?;
    let mname = Name::from_ascii(&zone.ns).ok()?;
    let rname = Name::from_ascii(format!("hostmaster.{}", zone.name)).ok()?;
    let soa = SOA::new(mname, rname, 1, 3600, 600, 86400, 60);
    Some(Record::from_rdata(apex, TTL_RECORD, RData::SOA(soa)))
}

/// Slot di `SLOT_LEN` caratteri in base32 minuscola (`[a-z2-7]`).
fn valid_id(s: &str) -> bool {
    s.len() == crate::slots::SLOT_LEN && s.bytes().all(|b| matches!(b, b'a'..=b'z' | b'2'..=b'7'))
}

/// Decodifica l'etichetta IP (`192-168-1-49`, `fd00--1`). `None` se non è un IP.
fn ip_label(label: &str) -> Option<IpAddr> {
    if let Ok(ip) = label.replace('-', ".").parse::<Ipv4Addr>() {
        return Some(IpAddr::V4(ip));
    }
    label.replace('-', ":").parse::<Ipv6Addr>().ok().map(IpAddr::V6)
}

/// Indirizzi con un nome nella zona: IPv4 privato o link-local; IPv6 ULA, link-local o
/// globale unicast (`2000::/3`). Il globale serve quando il router scarta gli `A` privati.
fn has_name(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_link_local(),
        IpAddr::V6(ip) => {
            let first = ip.segments()[0];
            first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80 || first & 0xe000 == 0x2000
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::Mutex;

    use hickory_proto::op::Query;

    use super::*;

    const ID: &str = "xj4bnp4pah";

    fn zone() -> Zone {
        Zone {
            name: "lan.example.net".into(),
            ns: "ns1.example.net".into(),
            txt: Mutex::default(),
            account_uri: "https://acme.test/acct/1".into(),
            blocked: HashSet::from(["blockedaaa".to_owned()]),
            psl: "https://github.com/publicsuffix/list/pull/1".into(),
        }
    }

    fn ask(zone: &Zone, name: &str, qtype: RecordType) -> Message {
        let mut req = Message::query();
        req.add_query(Query::query(Name::from_ascii(name).unwrap(), qtype));
        let wire = req.to_vec().unwrap();
        let resp = Message::from_vec(&answer(zone, &wire).expect("risposta")).unwrap();
        assert_eq!(resp.metadata.id, req.metadata.id);
        assert_eq!(resp.queries.len(), 1);
        resp
    }

    fn has_soa_authority(resp: &Message) -> bool {
        resp.authorities.iter().any(|r| r.record_type() == RecordType::SOA)
    }

    #[test]
    fn a_private_v4() {
        let name = format!("192-168-1-49.{}.lan.example.net.", ID);
        let resp = ask(&zone(), &name, RecordType::A);
        assert_eq!(resp.metadata.response_code, ResponseCode::NoError);
        assert!(resp.metadata.authoritative);
        assert_eq!(resp.answers.len(), 1);
        assert!(matches!(
            resp.answers[0].data,
            RData::A(A(ip)) if ip.octets() == [192, 168, 1, 49]
        ));
    }

    #[test]
    fn a_public_v4_is_nxdomain() {
        let name = format!("8-8-8-8.{}.lan.example.net.", ID);
        let resp = ask(&zone(), &name, RecordType::A);
        assert_eq!(resp.metadata.response_code, ResponseCode::NXDomain);
        assert!(resp.answers.is_empty());
        assert!(has_soa_authority(&resp));
    }

    #[test]
    fn aaaa_private_v6() {
        let name = format!("fd00--1.{}.lan.example.net.", ID);
        let resp = ask(&zone(), &name, RecordType::AAAA);
        assert_eq!(resp.metadata.response_code, ResponseCode::NoError);
        assert_eq!(resp.answers.len(), 1);
        assert!(matches!(
            resp.answers[0].data,
            RData::AAAA(AAAA(ip)) if ip.segments() == [0xfd00, 0, 0, 0, 0, 0, 0, 1]
        ));
    }

    #[test]
    fn aaaa_global_v6() {
        let name = format!("2001-db8--1.{}.lan.example.net.", ID);
        let resp = ask(&zone(), &name, RecordType::AAAA);
        assert_eq!(resp.metadata.response_code, ResponseCode::NoError);
        assert!(matches!(
            resp.answers[..],
            [Record { data: RData::AAAA(AAAA(ip)), .. }] if ip.segments() == [0x2001, 0xdb8, 0, 0, 0, 0, 0, 1]
        ));
    }

    #[test]
    fn aaaa_multicast_v6_is_nxdomain() {
        let name = format!("ff02--1.{}.lan.example.net.", ID);
        let resp = ask(&zone(), &name, RecordType::AAAA);
        assert_eq!(resp.metadata.response_code, ResponseCode::NXDomain);
    }

    #[test]
    fn aaaa_on_v4_label_is_nodata() {
        let name = format!("192-168-1-49.{}.lan.example.net.", ID);
        let resp = ask(&zone(), &name, RecordType::AAAA);
        assert_eq!(resp.metadata.response_code, ResponseCode::NoError);
        assert!(resp.answers.is_empty());
        assert!(has_soa_authority(&resp));
    }

    #[test]
    fn txt_present() {
        let zone = zone();
        zone.txt.lock().unwrap().insert(ID.into(), "token-acme".into());
        let name = format!("_acme-challenge.{}.lan.example.net.", ID);
        let resp = ask(&zone, &name, RecordType::TXT);
        assert_eq!(resp.metadata.response_code, ResponseCode::NoError);
        assert_eq!(resp.answers.len(), 1);
        assert_eq!(resp.answers[0].record_type(), RecordType::TXT);
    }

    #[test]
    fn txt_absent_is_nodata() {
        let name = format!("_acme-challenge.{}.lan.example.net.", ID);
        let resp = ask(&zone(), &name, RecordType::TXT);
        assert_eq!(resp.metadata.response_code, ResponseCode::NoError);
        assert!(resp.answers.is_empty());
        assert!(has_soa_authority(&resp));
    }

    #[test]
    fn apex_caa_pins_account_and_dns01() {
        let resp = ask(&zone(), "lan.example.net.", RecordType::CAA);
        assert_eq!(resp.answers.len(), 2);
        let text: String = resp.answers.iter().map(|r| r.to_string()).collect();
        assert!(text.contains("https://acme.test/acct/1") && text.contains("dns-01"));
    }

    #[test]
    fn apex_soa_and_ns() {
        let soa = ask(&zone(), "lan.example.net.", RecordType::SOA);
        assert_eq!(soa.answers.len(), 1);
        assert_eq!(soa.answers[0].record_type(), RecordType::SOA);

        let ns = ask(&zone(), "lan.example.net.", RecordType::NS);
        assert_eq!(ns.answers.len(), 1);
        assert!(matches!(
            &ns.answers[0].data,
            RData::NS(NS(name)) if name.to_lowercase() == Name::from_ascii("ns1.example.net.").unwrap()
        ));
    }

    #[test]
    fn blocked_slot_is_nxdomain() {
        let z = zone();
        z.txt.lock().unwrap().insert("blockedaaa".into(), "token".into());
        for (name, qtype) in [
            ("192-168-1-49.blockedaaa.lan.example.net.", RecordType::A),
            ("_acme-challenge.blockedaaa.lan.example.net.", RecordType::TXT),
            ("blockedaaa.lan.example.net.", RecordType::A),
        ] {
            assert_eq!(ask(&z, name, qtype).metadata.response_code, ResponseCode::NXDomain, "{name}");
        }
    }

    #[test]
    fn psl_txt() {
        let resp = ask(&zone(), "_psl.lan.example.net.", RecordType::TXT);
        assert_eq!(resp.answers.len(), 1);
        assert!(resp.answers[0].to_string().contains("publicsuffix/list/pull/1"));

        let mut empty = zone();
        empty.psl.clear();
        let resp = ask(&empty, "_psl.lan.example.net.", RecordType::TXT);
        assert_eq!(resp.metadata.response_code, ResponseCode::NXDomain);
    }

    #[test]
    fn outside_zone_is_refused() {
        let resp = ask(&zone(), "host.example.org.", RecordType::A);
        assert_eq!(resp.metadata.response_code, ResponseCode::Refused);
        assert!(!resp.metadata.authoritative);
        assert!(resp.answers.is_empty());
        assert!(resp.authorities.is_empty());
    }

    #[test]
    fn undecodable_query_is_none() {
        assert!(answer(&zone(), &[1, 2, 3]).is_none());
    }
}
