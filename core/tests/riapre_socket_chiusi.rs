//! iOS chiude i socket di un'app sospesa. `pid_shutdown_sockets` fa lo stesso su macOS, ma
//! sull'intero processo: per questo il test sta da solo nel suo binario.
#![cfg(target_os = "macos")]

use droplink_core::{api, cert, h3, server};
use std::net::{TcpStream, UdpSocket};
use std::time::{Duration, Instant};

extern "C" {
    fn pid_shutdown_sockets(pid: i32, level: i32) -> i32;
}

/// Un endpoint QUIC vivo risponde a una versione sconosciuta con Version Negotiation.
fn quic_alive(port: u16) -> bool {
    let mut pkt = vec![0u8; 1200];
    pkt[..5].copy_from_slice(&[0xc0, 0x1a, 0x2a, 0x3a, 0x4a]);
    pkt[5] = 8;
    pkt[14] = 8;
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    s.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
    s.connect(("127.0.0.1", port)).unwrap();
    s.send(&pkt).is_ok() && s.recv(&mut [0; 1500]).is_ok()
}

/// CPU usata finora dal processo.
fn cpu_ms() -> i64 {
    let mut r: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut r) };
    (r.ru_utime.tv_sec + r.ru_stime.tv_sec) * 1000 + (r.ru_utime.tv_usec + r.ru_stime.tv_usec) as i64 / 1000
}

fn tcp_alive(port: u16) -> bool {
    TcpStream::connect(("127.0.0.1", port)).is_ok()
}

fn wait_alive(port: u16) {
    let t = Instant::now();
    while !(tcp_alive(port) && quic_alive(port) && quic_alive(port + 1)) {
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "http={} h3={} quic={}", tcp_alive(port), quic_alive(port), quic_alive(port + 1)
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn riapre_http_quic_e_h3() {
    let dir = std::env::temp_dir().join(format!("dl-reopen-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("DROPLINK_DATA_DIR", &dir);
    std::env::set_var("DROPLINK_LAN_CERT_RELAY", "http://127.0.0.1:9");
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    api::start(port).unwrap();
    let (chain, key) = cert::generate_self_signed().unwrap();
    h3::install(vec![chain], key, port).unwrap();
    wait_alive(port);

    // Due giri: dopo la riapertura un secondo blocco deve funzionare uguale.
    for _ in 0..2 {
        assert_eq!(unsafe { pid_shutdown_sockets(std::process::id() as i32, 2) }, 0);
        let cpu = cpu_ms();
        std::thread::sleep(Duration::from_secs(1));
        assert!(cpu_ms() - cpu < 300, "i socket morti girano a vuoto");
        assert!(!tcp_alive(port) && !quic_alive(port) && !quic_alive(port + 1));
        server::reopen_closed_sockets();
        wait_alive(port);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
