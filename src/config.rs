//! 配置：与 exe 同目录的 net-tray.json（portable，不写注册表/系统目录）。

use std::fs;
use std::path::PathBuf;

use crate::json::{self, Json};

#[derive(Clone, PartialEq)]
pub struct Config {
    /// 轮询间隔（秒）
    pub interval_secs: u64,
    /// 单个探测超时（毫秒）
    pub timeout_ms: u64,
    /// 本地网络检测地址（国内可达性）
    pub local: Vec<String>,
    /// 港澳台海外检测地址（itdog.plus / lvhai.org 等，无需翻墙的海外可达性）
    pub gangao: Vec<String>,
    /// Google 等特殊网络检测地址（需翻墙才可达）
    pub google: Vec<String>,
    /// 启动时是否自动从 itdog.cn 同步检测地址
    pub auto_sync: bool,
    /// 是否每小时自动从 itdog.cn 同步一次检测地址（右键菜单可切换）
    pub auto_sync_hourly: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            interval_secs: 30,
            timeout_ms: 5000,
            // 效仿 itdog.cn/localhost 页面自身的检测端点
            local: vec![
                "https://ipv4.itdog.cn".to_string(),
                "https://ipv6.itdog.cn".to_string(),
            ],
            // 港澳台海外（免翻墙）：itdog.plus 测 IPv4，www.itdog.plus 测 IPv6
            gangao: vec![
                "https://itdog.plus".to_string(),
                "https://www.itdog.plus".to_string(),
            ],
            // Google 等特殊网络（需翻墙才可达）：lvhai.org 测 IPv4，www.lvhai.org 测 IPv6
            google: vec![
                "https://lvhai.org".to_string(),
                "https://www.lvhai.org".to_string(),
            ],
            auto_sync: true,
            auto_sync_hourly: false,
        }
    }
}

pub fn path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("net-tray.json")))
        .unwrap_or_else(|| std::env::temp_dir().join("net-tray.json"))
}

fn clean_urls(items: &[Json]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for it in items {
        if let Some(s) = it.as_str() {
            let s = s.trim().to_string();
            if (s.starts_with("https://") || s.starts_with("http://")) && !out.contains(&s) {
                out.push(s);
            }
        }
    }
    out
}

/// 兼容两种写法：["url", ...] 或 {"urls": ["url", ...]}
fn extract_urls(j: Option<&Json>) -> Vec<String> {
    match j {
        Some(Json::Arr(a)) => clean_urls(a),
        Some(o) => match o.get("urls") {
            Some(Json::Arr(a)) => clean_urls(a),
            _ => Vec::new(),
        },
        None => Vec::new(),
    }
}

/// 解析 JSON 应用到配置：缺失字段用默认值；地址列表为空时用默认值。
fn from_json(j: &Json) -> Config {
    let mut c = Config::default();
    if let Some(v) = j.get("interval_secs").and_then(Json::as_u64) {
        c.interval_secs = v.clamp(1, 3600);
    }
    if let Some(v) = j.get("timeout_ms").and_then(Json::as_u64) {
        c.timeout_ms = v.clamp(500, 60000);
    }
    if let Some(v) = j.get("auto_sync_itdog").and_then(Json::as_bool) {
        c.auto_sync = v;
    }
    if let Some(v) = j.get("auto_sync_hourly").and_then(Json::as_bool) {
        c.auto_sync_hourly = v;
    }
    let local = extract_urls(j.get("local"));
    if !local.is_empty() {
        c.local = local;
    }
    // 港澳台海外：优先新键 gangao；旧配置只有 overseas 时沿用（向后兼容）
    let gangao = extract_urls(j.get("gangao"));
    let gangao = if gangao.is_empty() {
        extract_urls(j.get("overseas"))
    } else {
        gangao
    };
    if !gangao.is_empty() {
        c.gangao = gangao;
    }
    let google = extract_urls(j.get("google"));
    if !google.is_empty() {
        c.google = google;
    }
    c
}

/// 严格读取：文件缺失或 JSON 解析失败返回 None，由调用方决定兜底
///（首次运行写默认文件；运行中保持旧配置，不回落默认、不动用户文件）。
pub fn load_strict() -> Option<Config> {
    let text = fs::read_to_string(path()).ok()?;
    let j = json::parse(&text).ok()?;
    Some(from_json(&j))
}

pub fn load() -> Config {
    match fs::read_to_string(path()) {
        Ok(text) => match json::parse(&text) {
            Ok(j) => from_json(&j),
            Err(_) => Config::default(), // 解析失败：用默认值，不覆盖用户文件
        },
        Err(_) => {
            let c = Config::default();
            let _ = save(&c);
            c
        }
    }
}

pub fn save(c: &Config) -> std::io::Result<()> {
    fs::write(path(), to_json(c))
}

pub fn to_json(c: &Config) -> String {
    let mut s = String::with_capacity(512);
    s.push_str("{\n");
    s.push_str("  \"_comment\": \"net-tray 配置。interval_secs=轮询间隔秒; timeout_ms=单次探测超时毫秒; auto_sync_itdog=启动时自动从 itdog.cn 同步检测地址; auto_sync_hourly=每小时自动从 itdog 同步一次检测地址; local/gangao/google=检测地址列表(local=本地, gangao=港澳台海外, google=需翻墙的 Google 等特殊网络; 每组地址并发探测, 按端点回显 JSON 的 version 字段判 v4/v6 连通)\",\n");
    s.push_str(&format!("  \"interval_secs\": {},\n", c.interval_secs));
    s.push_str(&format!("  \"timeout_ms\": {},\n", c.timeout_ms));
    s.push_str(&format!(
        "  \"auto_sync_itdog\": {},\n",
        if c.auto_sync { "true" } else { "false" }
    ));
    s.push_str(&format!(
        "  \"auto_sync_hourly\": {},\n",
        if c.auto_sync_hourly { "true" } else { "false" }
    ));
    write_url_array(&mut s, "local", &c.local);
    s.push_str(",\n");
    write_url_array(&mut s, "gangao", &c.gangao);
    s.push_str(",\n");
    write_url_array(&mut s, "google", &c.google);
    s.push_str("\n}\n");
    s
}

fn write_url_array(s: &mut String, key: &str, urls: &[String]) {
    s.push_str(&format!("  \"{}\": [", key));
    for (i, u) in urls.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        s.push_str(&format!("\"{}\"", json::esc(u)));
    }
    s.push(']');
}
