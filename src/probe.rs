//! 探测逻辑：效仿 itdog.cn/localhost —— 对每组检测地址的每个地址发一次 HTTPS 请求，
//! 名称解析与协议族选择完全交给操作系统网络栈，探测代码不参与 DNS 判定；
//! 判定只看端点回显的标准 JSON：version=IPV4 记 v4 通、version=IPV6 记 v6 通。
//! 每组两个连接并发发起；超时时间内两个连接都超时 = 该组整体不通；
//! 否则按各连接返回的 JSON 判定 v4/v6（非 JSON 响应不计入任何一族）。

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use schannel::schannel_cred::{Builder as CredBuilder, Direction};
use schannel::tls_stream::{Builder as TlsBuilder, TlsStream};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Up = 0,
    Down = 1,
    /// 保留变体：仅用于 main.rs 首轮尚未探测时的「未判定」状态
    NoFamily = 2,
}

#[derive(Clone)]
pub struct Url {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub path: String,
}

pub fn parse_url(u: &str) -> Option<Url> {
    let (tls, rest) = if let Some(r) = u.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = u.strip_prefix("http://") {
        (false, r)
    } else {
        return None;
    };
    let (authority, tail) = match rest.find(['?', '#']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    // 查询串要保留进请求路径（DoH 等接口靠 query 传参）；# 片段丢弃。
    let (query, _fragment) = match tail.find('#') {
        Some(i) => (&tail[..i], &tail[i..]),
        None => (tail, ""),
    };
    let (hostpart, pathpart) = match authority.find('/') {
        Some(i) => (&authority[..i], &authority[i..]),
        None => (authority, "/"),
    };
    let (host, port) = match hostpart.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().ok()?),
        None => (hostpart.to_string(), if tls { 443 } else { 80 }),
    };
    if host.is_empty() {
        return None;
    }
    let path = if pathpart.is_empty() && query.is_empty() {
        "/".to_string()
    } else {
        format!("{}{}", pathpart, query)
    };
    Some(Url { host, port, tls, path })
}

/// 单个连接的探测结果。
#[derive(Clone, Debug)]
pub enum ConnRes {
    /// 超时预算耗尽仍未拿到完整响应
    Timeout,
    /// 解析/连接/TLS/写请求失败
    Failed,
    /// 拿到了响应体但不是标准 JSON（错误页等）
    NonJson,
    /// 标准 JSON 回显：version + 客户端公网 IP/地理位置
    Json { version: String, echo: Option<Echo> },
}

/// 连接 url 的 host:port：系统解析器给出地址逐个尝试，总预算 timeout。
/// 失败时返回对应失败种类（超时 / 其它）。
/// 成功时返回 (流, TCP 连接建立耗时)——耗时只计 connect 阶段（≈1 RTT，与 ping 同口径），不含 DNS 解析。
fn open_stream(u: &Url, timeout: Duration) -> Result<(TcpStream, Duration), ConnRes> {
    let start = Instant::now();
    let addrs = match (u.host.as_str(), u.port).to_socket_addrs() {
        Ok(it) => it.collect::<Vec<_>>(),
        Err(_) => return Err(ConnRes::Failed),
    };
    for addr in addrs {
        let remain = timeout.saturating_sub(start.elapsed());
        if remain.is_zero() {
            return Err(ConnRes::Timeout);
        }
        let ct = Instant::now();
        match TcpStream::connect_timeout(&addr, remain) {
            Ok(s) => {
                let conn = ct.elapsed();
                let _ = s.set_nodelay(true);
                // 读超时 = 连接时剩余预算；TLS 读穿透到内层流
                let _ = s.set_read_timeout(Some(remain));
                return Ok((s, conn));
            }
            Err(e) if e.kind() == ErrorKind::TimedOut => return Err(ConnRes::Timeout),
            Err(_) => continue,
        }
    }
    Err(ConnRes::Failed)
}

/// TLS 握手（证书校验默认开启，SNI=域名）
fn tls_connect(host: &str, stream: TcpStream) -> Option<TlsStream<TcpStream>> {
    let cred = CredBuilder::new().acquire(Direction::Outbound).ok()?;
    let mut b = TlsBuilder::new();
    b.domain(host);
    b.connect(cred, stream).ok()
}

fn request_line(host: &str, path: &str, ua: &str) -> String {
    format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {}\r\nAccept: */*\r\nConnection: close\r\n\r\n",
        path, host, ua
    )
}

/// 检测端点回显信息：客户端公网 IP + 地理位置（itdog 的 address 字段）。
#[derive(Clone, Default, Debug)]
pub struct Echo {
    pub ip: Option<String>,
    pub location: Option<String>,
}

/// 从 JSON 文本提取某个字符串字段的值（如 "ip"、"address"、"version"）。
fn extract_field(s: &str, key: &str) -> Option<String> {
    let pat = format!("\"{}\"", key);
    let i = s.find(&pat)?;
    let rest = &s[i + pat.len()..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    let after = after.strip_prefix('"')?;
    let end = after.find('"')?;
    let v = &after[..end];
    if v.is_empty() {
        None
    } else {
        // itdog 把 "/" 转义成 "\/"，还原为正常斜杠。
        Some(v.replace("\\/", "/"))
    }
}

/// 从响应体提取回显信息（ip + 位置）。itdog 检测端点回显客户端公网 IP 与地理位置。
fn extract_echo(s: &str) -> Option<Echo> {
    let ip = extract_field(s, "ip");
    let location = extract_field(s, "address");
    if ip.is_none() && location.is_none() {
        None
    } else {
        Some(Echo { ip, location })
    }
}

/// 拆分 HTTP 头部与响应体；不以 HTTP/ 开头视为非响应。
fn split_headers(text: &str) -> Option<(&str, &str)> {
    if !text.starts_with("HTTP/") {
        return None;
    }
    let pos = text.find("\r\n\r\n")?;
    Some((&text[..pos], &text[pos + 4..]))
}

/// 解码 chunked Transfer-Encoding 为完整响应体；非 chunked 原样返回。
/// itdog 端点的 200 响应带 Transfer-Encoding: chunked，原始字节流里
/// 响应体以 chunk 长度行开头，直接当 JSON 解析会失败。
fn dechunk(head: &str, body: &str) -> String {
    if !head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        return body.to_string();
    }
    let mut out = String::new();
    let mut rest = body;
    while let Some(p) = rest.find("\r\n") {
        let size_str = rest[..p].split([';', ' ']).next().unwrap_or("");
        let size = usize::from_str_radix(size_str.trim(), 16).unwrap_or(0);
        if size == 0 {
            break;
        }
        let data = &rest[p + 2..];
        let take = size.min(data.len());
        out.push_str(&data[..take]);
        let after = &data[take..];
        rest = after.strip_prefix("\r\n").unwrap_or(after);
    }
    out
}

/// 读响应体到连接关闭或预算耗尽。
fn read_body<R: Read>(io: &mut R, timeout: Duration, start: Instant) -> Vec<u8> {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if start.elapsed() >= timeout {
            break;
        }
        match io.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    buf
}

/// 发请求并按返回内容判定：标准 JSON（含 version 字段）→ Json；否则 NonJson/Failed/Timeout。
fn do_request<R: Read + Write>(io: &mut R, url: &Url, timeout: Duration, start: Instant) -> ConnRes {
    let req = request_line(&url.host, &url.path, "net-tray/0.1");
    if io.write_all(req.as_bytes()).is_err() || io.flush().is_err() {
        return ConnRes::Failed;
    }
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        if start.elapsed() >= timeout {
            return ConnRes::Timeout;
        }
        match io.read(&mut chunk) {
            Ok(0) => break,
            Err(e) => {
                if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) {
                    return ConnRes::Timeout;
                }
                break;
            }
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() >= 16384 {
                    break;
                }
            }
        }
    }
    if buf.is_empty() {
        return ConnRes::Failed;
    }
    let text = String::from_utf8_lossy(&buf);
    let (head, body0) = match split_headers(&text) {
        Some(x) => x,
        None => return ConnRes::NonJson,
    };
    let body = dechunk(head, body0);
    let body = body.trim_start();
    if !body.starts_with('{') {
        return ConnRes::NonJson;
    }
    let version = match extract_field(body, "version") {
        Some(v) => v,
        None => return ConnRes::NonJson,
    };
    ConnRes::Json {
        version,
        echo: extract_echo(&body),
    }
}

/// 单个地址、单个连接的一次探测（不碰 DNS：族由端点记录与系统栈决定）。
/// 返回 (结果, 延迟)——延迟口径见 probe_conn；连接未建立成功时为 ZERO。
fn probe_one(url: &Url, timeout: Duration) -> (ConnRes, Duration) {
    let start = Instant::now();
    probe_conn(url, timeout, start)
}

fn probe_conn(url: &Url, timeout: Duration, start: Instant) -> (ConnRes, Duration) {
    let (stream, conn) = match open_stream(url, timeout) {
        Ok(sc) => sc,
        Err(c) => return (c, Duration::ZERO),
    };
    if url.tls {
        let tls_t0 = Instant::now();
        let mut tls = match tls_connect(&url.host, stream) {
            Some(t) => t,
            None => return (ConnRes::Failed, conn),
        };
        let tls_elapsed = tls_t0.elapsed();
        // 延迟口径：直连时 TCP 建立耗时 ≈ 1 个 RTT，与 ping 同口径；
        // 经代理 TUN/fake-ip 的连接由本地协议栈代答握手（实测 www.lvhai.org
        // 解析为 198.18.0.12，连接耗时 <1ms），不反映真实路径——此时改用
        // TLS 握手耗时：TLS 端到端穿透代理，≈真实路径 1~2 个 RTT。
        // 判据：连接耗时 < 10ms 视为本地代答（直连探测端点实测 ≥40ms）。
        let latency = if conn.as_millis() < 10 { tls_elapsed } else { conn };
        (do_request(&mut tls, url, timeout, start), latency)
    } else {
        let mut s = stream;
        (do_request(&mut s, url, timeout, start), conn)
    }
}

/// 一组检测地址的判定：每个地址一条连接、全部并发，超时到达后统一判定。
/// 两个连接都超时 = 该组整体不通（v4/v6 均 Down）；
/// 否则看各连接返回的 JSON：version=IPV4 → v4 通，version=IPV6 → v6 通；
/// 非 JSON 响应（错误页等）不计入任何一族。
/// 返回末位附带组延迟：v6 优先——本组 v6 连通时取 v6 族内最快成功连接的耗时，
/// v6 不通时才取 v4 的（毫秒；直连=TCP 建立 ≈1 RTT 与 ping 同口径，经代理代答=TLS
/// 握手 ≈真实路径 1~2 个 RTT）；两族均无成功连接时 None。
fn probe_group(urls: &[String], timeout: Duration) -> (Outcome, Outcome, Option<Echo>, Option<Echo>, Option<u32>, Option<u32>, Option<u32>) {
    let parsed: Vec<Url> = urls.iter().filter_map(|u| parse_url(u)).collect();
    if parsed.is_empty() {
        return (Outcome::Down, Outcome::Down, None, None, None, None, None);
    }
    let mut handles = Vec::new();
    for url in parsed.iter().cloned() {
        handles.push(std::thread::spawn(move || probe_one(&url, timeout)));
    }
    let mut res: Vec<(ConnRes, Duration)> = Vec::new();
    for h in handles {
        match h.join() {
            Ok(r) => res.push(r),
            Err(_) => res.push((ConnRes::Failed, Duration::ZERO)),
        }
    }
    if res.iter().all(|(r, _)| matches!(r, ConnRes::Timeout)) {
        return (Outcome::Down, Outcome::Down, None, None, None, None, None);
    }
    let mut v4 = Outcome::Down;
    let mut v6 = Outcome::Down;
    let mut e4: Option<Echo> = None;
    let mut e6: Option<Echo> = None;
    let mut v4_ms: Option<u32> = None;
    let mut v6_ms: Option<u32> = None;
    for (r, d) in &res {
        if let ConnRes::Json { version, echo } = r {
            let ms = d.as_millis().min(u32::MAX as u128) as u32;
            match version.as_str() {
                "IPV4" => {
                    if v4 != Outcome::Up {
                        v4 = Outcome::Up;
                        if e4.is_none() {
                            e4 = echo.clone();
                        }
                    }
                    if v4_ms.map(|m| ms < m).unwrap_or(true) {
                        v4_ms = Some(ms);
                    }
                }
                "IPV6" => {
                    if v6 != Outcome::Up {
                        v6 = Outcome::Up;
                        if e6.is_none() {
                            e6 = echo.clone();
                        }
                    }
                    if v6_ms.map(|m| ms < m).unwrap_or(true) {
                        v6_ms = Some(ms);
                    }
                }
                _ => {}
            }
        }
    }
    // 组延迟取值：v6 优先——本组 v6 连通时显示 v6 的延迟，v6 不通时才显示 v4 的。
    let best_ms = if v6_ms.is_some() { v6_ms } else { v4_ms };
    (v4, v6, e4, e6, best_ms, v4_ms, v6_ms)
}

/// 一组检测地址的判定结果（IPv4 / IPv6 各一）及其回显。
#[derive(Clone)]
pub struct GroupResult {
    pub v4: Outcome,
    pub v6: Outcome,
    pub echo4: Option<Echo>,
    pub echo6: Option<Echo>,
    /// 最近一次探测的组延迟（毫秒）：v6 优先——本组 v6 连通时取 v6 族内最快成功连接的
    /// 耗时，v6 不通时才取 v4 的（直连=TCP 建立 ≈1 RTT；经代理代答握手=TLS 握手
    /// ≈真实路径 1~2 个 RTT）；两族均不通时 None。
    pub ms: Option<u32>,
    /// IPv4 族内最快成功连接耗时（毫秒）；该族不通时 None。供探测记录子菜单分族显示。
    pub v4_ms: Option<u32>,
    /// IPv6 族内最快成功连接耗时（毫秒）；该族不通时 None。供探测记录子菜单分族显示。
    pub v6_ms: Option<u32>,
}

/// 一轮完整探测的结果：本地 / 港澳台海外 / Google 等特殊网络 三组。
#[derive(Clone)]
pub struct Round {
    pub local: GroupResult,
    pub gangao: GroupResult,
    pub google: GroupResult,
}

/// 一轮完整探测。三组并发，组内每地址一条连接并发，总耗时约一个超时周期。
pub fn run_round(
    local: &[String],
    gangao: &[String],
    google: &[String],
    timeout: Duration,
) -> Round {
    std::thread::scope(|s| {
        let lj = s.spawn(|| probe_group(local, timeout));
        let gj = s.spawn(|| probe_group(gangao, timeout));
        let kj = s.spawn(|| probe_group(google, timeout));
        let (a, b, c) = (
            lj.join().unwrap_or((Outcome::Down, Outcome::Down, None, None, None, None, None)),
            gj.join().unwrap_or((Outcome::Down, Outcome::Down, None, None, None, None, None)),
            kj.join().unwrap_or((Outcome::Down, Outcome::Down, None, None, None, None, None)),
        );
        Round {
            local: GroupResult { v4: a.0, v6: a.1, echo4: a.2, echo6: a.3, ms: a.4, v4_ms: a.5, v6_ms: a.6 },
            gangao: GroupResult { v4: b.0, v6: b.1, echo4: b.2, echo6: b.3, ms: b.4, v4_ms: b.5, v6_ms: b.6 },
            google: GroupResult { v4: c.0, v6: c.1, echo4: c.2, echo6: c.3, ms: c.4, v4_ms: c.5, v6_ms: c.6 },
        }
    })
}

/// 抓取文本（同步 itdog 用），带超时。名称解析交给系统栈。
pub fn fetch_text(url: &str, timeout: Duration) -> Option<String> {
    let u = parse_url(url)?;
    let start = Instant::now();
    let (stream, _conn) = open_stream(&u, timeout).ok()?;
    let req = request_line(&u.host, &u.path, "Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
    if u.tls {
        let mut tls = tls_connect(&u.host, stream)?;
        if tls.write_all(req.as_bytes()).is_err() || tls.flush().is_err() {
            return None;
        }
        let body = read_body(&mut tls, timeout, start);
        if body.is_empty() {
            return None;
        }
        let text = String::from_utf8_lossy(&body);
        let (head, b) = split_headers(&text)?;
        Some(dechunk(head, b))
    } else {
        let mut s = stream;
        if s.write_all(req.as_bytes()).is_err() || s.flush().is_err() {
            return None;
        }
        let body = read_body(&mut s, timeout, start);
        if body.is_empty() {
            return None;
        }
        let text = String::from_utf8_lossy(&body);
        let (head, b) = split_headers(&text)?;
        Some(dechunk(head, b))
    }
}

fn state_name(a: Outcome, b: Outcome) -> &'static str {
    match (a, b) {
        (Outcome::Up, Outcome::Up) => "IPv4/IPv6 均连通",
        (Outcome::Up, _) | (_, Outcome::Up) => "仅 IPv4 连通",
        _ => "IPv4/IPv6 均不通",
    }
}

fn outcome_name(o: Outcome) -> &'static str {
    match o {
        Outcome::Up => "连通",
        Outcome::Down => "不通",
        Outcome::NoFamily => "无记录",
    }
}

fn urls_json(list: &[String]) -> String {
    let mut s = String::from("[");
    for (i, u) in list.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        s.push_str(&format!("\"{}\"", crate::json::esc(u)));
    }
    s.push(']');
    s
}

/// 汇总为 JSON 报告（--selftest 用）
pub fn report_json(
    local: &[String],
    gangao: &[String],
    google: &[String],
    interval_secs: u64,
    timeout_ms: u64,
) -> String {
    let t = Duration::from_millis(timeout_ms);
    let round = run_round(local, gangao, google, t);
    let show_ip = |e: &Option<Echo>| -> String {
        e.as_ref().and_then(|e| e.ip.clone()).unwrap_or_else(|| "未获取".to_string())
    };
    let show_loc = |e: &Option<Echo>| -> String {
        e.as_ref().and_then(|e| e.location.clone()).unwrap_or_else(|| "—".to_string())
    };
    let block = |name: &str, g: &GroupResult, urls: &[String]| -> String {
        format!(
            "  \"{}\": {{\n    \"状态\": \"{}\",\n    \"ipv4\": \"{}\",\n    \"ipv6\": \"{}\",\n    \"检测地址\": {}\n  }}",
            name,
            state_name(g.v4, g.v6),
            outcome_name(g.v4),
            outcome_name(g.v6),
            urls_json(urls)
        )
    };
    let json = format!(
        "{{\n{},\n  \"轮询间隔秒\": {},\n  \"超时毫秒\": {}\n}}\n",
        [
            block("本地网络", &round.local, local),
            block("港澳台海外", &round.gangao, gangao),
            block("Google等特殊网络", &round.google, google),
        ]
        .join(",\n"),
        interval_secs,
        timeout_ms,
    );
    format!(
        "{}[本地v4 {} · {} | 本地v6 {} | 港澳台v4 {} · {} | 港澳台v6 {} | Google v4 {} · {} | Google v6 {}]\n",
        json,
        show_ip(&round.local.echo4),
        show_loc(&round.local.echo4),
        show_ip(&round.local.echo6),
        show_ip(&round.gangao.echo4),
        show_loc(&round.gangao.echo4),
        show_ip(&round.gangao.echo6),
        show_ip(&round.google.echo4),
        show_loc(&round.google.echo4),
        show_ip(&round.google.echo6)
    )
}
