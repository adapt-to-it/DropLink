use droplink_proto::stream::{Header, Request, Status, HEADER_LEN};
use droplink_proto::{ClientMsg, ErrorCode, RelayMsg};
use serde_json::Value;

const STREAM: &str = include_str!("../vectors/stream.json");
const MESSAGES: &str = include_str!("../vectors/messages.json");

/// Numero u64 del vettore; `"max"` vale `u64::MAX`.
fn u64_of(v: &Value) -> u64 {
    match v {
        Value::String(s) if s == "max" => u64::MAX,
        other => other.as_u64().expect("numero u64"),
    }
}

fn status_of(n: u64) -> Status {
    match n {
        0 => Status::Ok,
        1 => Status::NotShared,
        2 => Status::BadRange,
        _ => panic!("status {n} sconosciuto nel vettore"),
    }
}

fn bytes_of(text: &str) -> Vec<u8> {
    hex::decode(text).expect("hex valido nel vettore")
}

#[test]
fn requests_encode_and_decode() {
    let v: Value = serde_json::from_str(STREAM).unwrap();
    let cases = v["requests"].as_array().unwrap();
    assert!(cases.len() >= 4);
    for case in cases {
        let req = Request {
            id: case["id"].as_str().unwrap().to_string(),
            offset: u64_of(&case["offset"]),
            end: u64_of(&case["end"]),
        };
        let text = case["hex"].as_str().unwrap();
        assert_eq!(hex::encode(req.encode()), text, "encode di {}", req.id);
        assert_eq!(Request::decode(&bytes_of(text)), Some(req), "decode di {text}");
    }
}

#[test]
fn bad_requests_are_rejected() {
    let v: Value = serde_json::from_str(STREAM).unwrap();
    let cases = v["bad_requests"].as_array().unwrap();
    assert!(cases.len() >= 5);
    for case in cases {
        let text = case.as_str().unwrap();
        assert_eq!(Request::decode(&bytes_of(text)), None, "doveva essere rifiutata: {text}");
    }
}

#[test]
fn headers_encode_and_decode() {
    let v: Value = serde_json::from_str(STREAM).unwrap();
    let cases = v["headers"].as_array().unwrap();
    assert!(cases.len() >= 3);
    for case in cases {
        let header = Header {
            status: status_of(case["status"].as_u64().unwrap()),
            size: u64_of(&case["size"]),
        };
        let text = case["hex"].as_str().unwrap();
        assert_eq!(hex::encode(header.encode()), text);
        let arr: [u8; HEADER_LEN] = bytes_of(text).try_into().expect("9 byte");
        assert_eq!(Header::decode(&arr), Some(header));
    }
}

#[test]
fn header_with_unknown_status_is_rejected() {
    let arr = [3u8, 0, 0, 0, 0, 0, 0, 0, 1];
    assert_eq!(Header::decode(&arr), None);
}

#[test]
fn ranges() {
    let v: Value = serde_json::from_str(STREAM).unwrap();
    let cases = v["ranges"].as_array().unwrap();
    assert!(cases.len() >= 6);
    for case in cases {
        let req = Request {
            id: "00".to_string(),
            offset: u64_of(&case["offset"]),
            end: u64_of(&case["end"]),
        };
        let size = u64_of(&case["size"]);
        let got = req.range(size);
        if case["bad"].as_bool() == Some(true) {
            assert_eq!(got, Err(Status::BadRange), "offset {} end {}", req.offset, req.end);
        } else {
            let want = (u64_of(&case["start"]), u64_of(&case["stop"]));
            assert_eq!(got, Ok(want), "offset {} end {}", req.offset, req.end);
        }
    }
}

#[test]
fn messages_round_trip() {
    let v: Value = serde_json::from_str(MESSAGES).unwrap();
    let client = v["client"].as_array().unwrap();
    let relay = v["relay"].as_array().unwrap();
    assert!(client.len() + relay.len() >= 11);

    for entry in client {
        let msg: ClientMsg = serde_json::from_value(entry.clone())
            .unwrap_or_else(|e| panic!("client non parsa {entry}: {e}"));
        assert_eq!(serde_json::to_value(&msg).unwrap(), *entry);
    }

    for entry in relay {
        let msg: RelayMsg = serde_json::from_value(entry.clone())
            .unwrap_or_else(|e| panic!("relay non parsa {entry}: {e}"));
        if entry["code"] == "relay_futuro" {
            assert_eq!(
                msg,
                RelayMsg::Error { code: ErrorCode::Unknown, message: None },
                "codice sconosciuto"
            );
            continue;
        }
        assert_eq!(serde_json::to_value(&msg).unwrap(), *entry);
    }
}
