//! 自动同步 itdog.cn/localhost 的检测地址：
//! 抓取页面 → 找 /_next/static/chunks/*.js → 取含 "ipv4.itdog.cn" 的 chunk
//! → 抽取 https:// URL → 按域名分类（itdog.cn 系=本地、itdog.plus 系=港澳台海外、
//! lvhai 系=Google 类）→ 写回配置。

use crate::config::Config;
use crate::probe::fetch_text;
use std::time::Duration;

const MARKER: &str = "ipv4.itdog.cn";

fn classify(url: &str) -> Option<&'static str> {
    // 返回 "local" / "gangao" / "google" / None（非检测类地址）。
    // lvhai.org / www.lvhai.org 是 Google 类检测端点（需翻墙），itdog.plus 系是港澳台海外类。
    let host = url
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .split(['/', '?', '#'])
        .next()?;
    let host = host.to_ascii_lowercase();
    if host.contains("lvhai") {
        return Some("google");
    }
    if host.ends_with(".itdog.cn") || host == "itdog.cn" {
        return Some("local");
    }
    if host.ends_with("itdog.plus") {
        return Some("gangao");
    }
    None
}

/// 返回 (新本地地址列表, 新港澳台海外地址列表, 新 Google 类地址列表, 是否成功)
pub fn sync_urls(timeout: Duration) -> (Vec<String>, Vec<String>, Vec<String>, bool) {
    let page = match fetch_text("https://www.itdog.cn/localhost/", timeout) {
        Some(p) => p,
        None => return (Vec::new(), Vec::new(), Vec::new(), false),
    };
    // 收集 chunk 脚本路径
    let mut chunks: Vec<String> = Vec::new();
    let bytes = page.as_bytes();
    let pat = b"/_next/static/chunks/";
    let mut i = 0usize;
    while let Some(pos) = find(&bytes[i..], pat) {
        let start = i + pos;
        let end_rel = &page[start..];
        let end = match end_rel.find(|c: char| c == '"' || c == '\'' || c == '\\' || c == ' ') {
            Some(e) => start + e,
            None => page.len(),
        };
        let chunk = &page[start..end];
        if chunk.ends_with(".js") && !chunks.contains(&chunk.to_string()) {
            chunks.push(chunk.to_string());
        }
        i = end.max(start + 1);
    }
    if chunks.is_empty() {
        return (Vec::new(), Vec::new(), Vec::new(), false);
    }
    // 逐个抓 chunk，找到含 MARKER 的那个，抽 URL（每个 chunk 重试 3 次抗网络抖动）
    let mut local: Vec<String> = Vec::new();
    let mut gangao: Vec<String> = Vec::new();
    let mut google: Vec<String> = Vec::new();
    let mut found = false;
    for chunk in &chunks {
        let url = format!("https://www.itdog.cn{}", chunk);
        let mut js = None;
        for _ in 0..3 {
            if let Some(j) = fetch_text(&url, timeout) {
                js = Some(j);
                break;
            }
        }
        let js = match js {
            Some(j) => j,
            None => continue,
        };
        if !js.contains(MARKER) {
            continue;
        }
        found = true;
        extract_urls(&js, &mut local, &mut gangao, &mut google);
    }
    if !found || (local.is_empty() && gangao.is_empty() && google.is_empty()) {
        return (Vec::new(), Vec::new(), Vec::new(), false);
    }
    dedup_family(&mut local);
    dedup_family(&mut gangao);
    dedup_family(&mut google);
    (local, gangao, google, true)
}

/// 从 URL 取 host（去 scheme，取到第一个 / ? # : 为止）。
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let end = rest.find(['/', '?', '#', ':']).unwrap_or(rest.len());
    &rest[..end]
}

/// 同一组内若同时存在主机名带 ipv4/ipv6 提示的单栈地址，
/// 丢弃双栈地址（如 test.itdog.cn 同时有 v4/v6 记录，与 ipv4.itdog.cn 重复），
/// 只留单栈两条，保证每组恰好两条连接各测一族。无提示的组不受影响。
fn dedup_family(urls: &mut Vec<String>) {
    let has4 = urls.iter().any(|u| host_of(u).contains("ipv4"));
    let has6 = urls.iter().any(|u| host_of(u).contains("ipv6"));
    if has4 && has6 {
        urls.retain(|u| {
            let h = host_of(u);
            h.contains("ipv4") || h.contains("ipv6")
        });
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// 从 JS 文本抽 http(s):// URL，按域名分类去重。
/// 先还原 JSON 内嵌形式的转义斜杠（https:\/\/ → https://），
/// 避免 URL 在 "\" 终止符处被截断成 "https:" 而整条丢失。
fn extract_urls(js: &str, local: &mut Vec<String>, gangao: &mut Vec<String>, google: &mut Vec<String>) {
    let js = js.replace("\\/", "/");
    let bytes = js.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'h' && js[i..].starts_with("http") {
            let rest = &js[i..];
            let end = rest
                .find(|c: char| c == '"' || c == '\'' || c == '`' || c == '\\' || c == ' ' || c == ')')
                .unwrap_or(rest.len());
            let url = &rest[..end];
            if let Some(kind) = classify(url) {
                let u = url.to_string();
                if kind == "local" {
                    if !local.contains(&u) {
                        local.push(u);
                    }
                } else if kind == "gangao" {
                    if !gangao.contains(&u) {
                        gangao.push(u);
                    }
                } else if !google.contains(&u) {
                    google.push(u);
                }
            }
            i += end.max(1);
        } else {
            i += 1;
        }
    }
}

/// 同步并写回配置。返回是否成功及说明。
pub fn sync_into_config(cfg: &mut Config) -> &'static str {
    let (local, gangao, google, ok) = sync_urls(Duration::from_millis(8000));
    if ok {
        if !local.is_empty() {
            cfg.local = local;
        }
        if !gangao.is_empty() {
            cfg.gangao = gangao;
        }
        if !google.is_empty() {
            cfg.google = google;
        }
        "更新成功"
    } else {
        "更新失败（网络不通或页面结构变化），沿用原检测地址"
    }
}
