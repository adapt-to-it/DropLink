use droplink_proto::{hello_message, parse_share_input, relay_host, share_link};
use ed25519_dalek::{Signer, SigningKey};
use serde::Deserialize;

#[derive(Deserialize)]
struct InputCase {
    input: String,
    #[serde(default)]
    invalid: bool,
    relay: Option<String>,
    code: Option<String>,
    node_id: Option<String>,
}

#[derive(Deserialize)]
struct HelloCase {
    seed: String,
    host: String,
    nonce: String,
    message: String,
    node_id: String,
    sig: String,
}

#[test]
fn input_vectors() {
    let cases: Vec<InputCase> =
        serde_json::from_str(include_str!("../vectors/input.json")).unwrap();
    for case in cases {
        let got = parse_share_input(&case.input);
        if case.invalid {
            assert!(got.is_none(), "{:?} doveva essere rifiutato, ottenuto {:?}", case.input, got);
            continue;
        }
        let got = got.unwrap_or_else(|| panic!("{:?} rifiutato", case.input));
        assert_eq!(got.relay.as_deref(), case.relay.as_deref(), "relay di {:?}", case.input);
        assert_eq!(Some(got.code.as_str()), case.code.as_deref(), "codice di {:?}", case.input);
        assert_eq!(got.node_id.as_deref(), case.node_id.as_deref(), "node_id di {:?}", case.input);
    }
}

#[test]
fn hello_vector() {
    let case: HelloCase = serde_json::from_str(include_str!("../vectors/hello.json")).unwrap();
    let seed: [u8; 32] = hex::decode(&case.seed).unwrap().try_into().unwrap();
    let key = SigningKey::from_bytes(&seed);
    let message = hello_message(&case.host, &case.nonce);
    assert_eq!(message, case.message, "message");
    let node_id = hex::encode(key.verifying_key().to_bytes());
    assert_eq!(node_id, case.node_id, "node_id reale: {node_id}");
    let sig = hex::encode(key.sign(message.as_bytes()).to_bytes());
    assert_eq!(sig, case.sig, "sig reale: {sig}");
}

#[test]
fn relay_host_cases() {
    assert_eq!(relay_host("https://Share.DropLnk.App/t/ABC123").as_deref(), Some("share.droplnk.app"));
    assert_eq!(relay_host("https://share.droplnk.app:443/x").as_deref(), Some("share.droplnk.app"));
    assert_eq!(relay_host("http://localhost:8080/").as_deref(), Some("localhost:8080"));
    assert_eq!(relay_host("ws://relay.example:80").as_deref(), Some("relay.example"));
    assert_eq!(relay_host("wss://[::1]:8443").as_deref(), Some("[::1]:8443"));
    assert_eq!(relay_host("ftp://relay.example"), None);
}

#[test]
fn share_link_cases() {
    let nid = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    assert_eq!(
        share_link("https://share.droplnk.app/t/ABC123", nid),
        format!("https://share.droplnk.app/t/ABC123#{nid}")
    );
}
