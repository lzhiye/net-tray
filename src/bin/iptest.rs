use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;
use schannel::schannel_cred::{Builder as CredBuilder, Direction};
use schannel::tls_stream::Builder as TlsBuilder;

fn fetch(url: &str, force_v6: bool, timeout: Duration) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let (host, _path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
None => (rest, "/"),
    };
    let host = host.to_string();
    let addrs: Vec<_> = (host.as_str(), 443u16).to_socket_addrs().ok()?.collect();
    let ip = if force_v6 {
        addrs.iter().find(|a| a.ip().is_ipv6()).map(|a| a.ip().to_string())
    } else {
        addrs.iter().find(|a| a.ip().is_ipv4()).map(|a| a.ip().to_string())
    }?;
    let ipaddr: std::net::IpAddr = ip.parse().ok()?;
    let stream = TcpStream::connect_timeout(&std::net::SocketAddr::new(ipaddr, 443), timeout).ok()?;
    let cred = CredBuilder::new().acquire(Direction::Outbound).ok()?;
    let mut tls = TlsBuilder::new();
    tls.domain(&host);
    let mut tls = tls.connect(cred, stream).ok()?;
    let req = format!("GET / HTTP/1.1\r\nHost: {}\r\nUser-Agent: net-tray/0.1\r\nAccept: */*\r\nConnection: close\r\n\r\n", host);
    tls.write_all(req.as_bytes()).ok()?;
    tls.flush().ok()?;
    let mut body = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match tls.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => body.extend_from_slice(&buf[..n]),
        }
    }
    if let Some(pos) = body.windows(4).position(|w| w == b"\r\n\r\n") {
        return Some(String::from_utf8_lossy(&body[pos + 4..]).to_string());
    }
    Some(String::from_utf8_lossy(&body).to_string())
}

fn main() {
    let t = Duration::from_secs(6);
    for (name, url, v6) in &[
        ("itdog.plus(v4)", "https://itdog.plus", false),
        ("lvhai.org(v4)", "https://lvhai.org", false),
        ("www.lvhai.org(v4)", "https://www.lvhai.org", false),
    ] {
        match fetch(url, *v6, t) {
            Some(b) => println!("=== {} ===\n{}\n", name, if b.len() > 300 { b[..300].to_string() } else { b }),
            None => println!("=== {} === FETCH FAIL\n", name),
        }
    }
}
