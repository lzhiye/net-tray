//! net-tray：托盘网络轮询检测工具（效仿 itdog.cn/localhost）。
//! 左半图标=本地网络，右半上半=港澳台海外、右半下半=Google 等特殊网络（需翻墙）；绿=双通，黄=仅v4通，红=均不通。
//! 灰色仅用于「首次检测结果出来前」的初始化态；之后每轮检测过程中保持上一轮
//! 结果的颜色不变，只在检测结果真正更新时才变色，避免每轮检测都闪灰造成频繁闪烁。
//! 悬停提示只显示信息（块标题/位置/IP），IPv6 超长时按节压缩；左键点击触发立即刷新（与菜单项同逻辑）。
//! 右键菜单按与提示相同的顺序列出完整未压缩信息，点击任一信息行即把该行复制到剪贴板；各组信息底部挂「探测历史」子菜单（最近 10 次+平均延迟）。

mod config;
mod icon;
mod itdog;
mod json;
mod probe;
mod win32;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use probe::{Echo, GroupResult, Outcome, Round};
use win32::*;

/// 单组一次探测的历史记录（右键菜单「XX 探测历史」子菜单用，三组通用）。
struct ProbeHist {
    /// 北京时间 HH:MM:SS
    hms: String,
    v4: Outcome,
    v6: Outcome,
    /// 该族连通时的最快成功连接耗时（毫秒）；不通时 None。
    v4_ms: Option<u32>,
    v6_ms: Option<u32>,
}

struct Globals {
    hwnd: HWND,
    last: Mutex<Round>,
    probing: Mutex<bool>,
    ready: Mutex<bool>,
    /// 探测圆点允许消失的时刻：now 早于此值即显示圆点（保证每轮圆点至少显示 1 秒）
    dot_until: Mutex<Instant>,
    old_icon: Mutex<HICON>,
    notice: Mutex<String>,
    /// 本地组探测历史环形缓冲（最近 10 次，最新在尾部）
    local_hist: Mutex<std::collections::VecDeque<ProbeHist>>,
    /// 港澳台组探测历史环形缓冲（最近 10 次，最新在尾部）
    gangao_hist: Mutex<std::collections::VecDeque<ProbeHist>>,
    /// Google 组探测历史环形缓冲（最近 10 次，最新在尾部）
    google_hist: Mutex<std::collections::VecDeque<ProbeHist>>,
}

static G: OnceLock<Globals> = OnceLock::new();
static REFRESH: AtomicBool = AtomicBool::new(false);
/// 每小时自动同步是否正在跑（防止重叠触发）
static SYNC_BUSY: AtomicBool = AtomicBool::new(false);
const WM_UPDATE: u32 = WM_APP + 1;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 毫秒→秒展示串：整秒不带小数点，非整秒保留一位小数（如 1500ms → "1.5"）
fn fmt_secs(ms: u64) -> String {
    if ms % 1000 == 0 {
        format!("{}", ms / 1000)
    } else {
        format!("{:.1}", ms as f64 / 1000.0)
    }
}

fn set_tip(nid: &mut NOTIFYICONDATAW, text: &str) {
    let w: Vec<u16> = text.encode_utf16().take(127).collect();
    nid.szTip = [0u16; 128];
    for (i, c) in w.iter().enumerate() {
        nid.szTip[i] = *c;
    }
}

fn color_of(a: Outcome, b: Outcome) -> icon::Rgb {
    match (a, b) {
        (Outcome::Up, Outcome::Up) => icon::GREEN,
        (Outcome::Up, _) | (_, Outcome::Up) => icon::YELLOW,
         _ => icon::RED,
     }
 }

/// 历史记录单行文本（无括号，靠分列对齐制造分隔感）：「HH:MM:SS  IPv4 440ms  IPv6 ×」
/// ——时间定宽 8 字符、IPv4/IPv6 标签定宽、数值左对齐填充到 6 字符宽，使三段各自成列、
/// 段边界上下行一致（替代被否决的方括号方案）；连通显示该族延迟（延迟本身即表达「通」，
/// 不另加对勾），不通/无记录显示 ×（左对齐紧跟标签、不悬空）。
/// 注意：菜单用系统字体，列对齐以字符数填充近似；若需像素级对齐或数字右对齐比较，需改自绘+等宽字体。
fn hist_line(hms: &str, v4: Outcome, v4_ms: Option<u32>, v6: Outcome, v6_ms: Option<u32>) -> String {
    let s4 = if v4 == Outcome::Up {
        v4_ms.map(|m| format!("{}ms", m)).unwrap_or_else(|| "通".to_string())
    } else {
        "×".to_string()
    };
    let s6 = if v6 == Outcome::Up {
        v6_ms.map(|m| format!("{}ms", m)).unwrap_or_else(|| "通".to_string())
    } else {
        "×".to_string()
    };
    format!("{:<8}  IPv4 {:<6}  IPv6 {:<6}", hms, s4, s6)
}

/// 平均延迟文本：对连通样本取算术均值并四舍五入到整毫秒；无样本返回 ×。
fn avg_ms(iter: impl Iterator<Item = u32>) -> String {
    let vals: Vec<u32> = iter.collect();
    if vals.is_empty() {
        return "×".to_string();
    }
    let sum: u64 = vals.iter().map(|&v| v as u64).sum();
    let avg = (sum as f64 / vals.len() as f64).round() as u32;
    format!("{}ms", avg)
}

/// 构建一组的「探测历史」子菜单并挂到父菜单（入口尾部附 v4/v6 平均延迟）。
/// base_id：历史行起始 ID（三组各占一段防冲突，点击复制复用 >=100 通道）。
/// 返回子菜单句柄，调用方在 TrackPopupMenu 后统一 DestroyMenu。
unsafe fn add_hist_submenu(
    parent: HMENU,
    hist: &Mutex<std::collections::VecDeque<ProbeHist>>,
    base_id: usize,
    copy_items: &mut Vec<(usize, String)>,
) -> HMENU {
    let hist_menu = CreatePopupMenu();
    let hist = hist.lock().unwrap();
    if hist.is_empty() {
        let w = wide("暂无记录");
        AppendMenuW(hist_menu, MF_STRING | MF_GRAYED, 0, w.as_ptr());
    } else {
        for (i, h) in hist.iter().rev().enumerate() {
            let text = hist_line(&h.hms, h.v4, h.v4_ms, h.v6, h.v6_ms);
            let w = wide(&text);
            let id = base_id + i;
            AppendMenuW(hist_menu, MF_STRING, id, w.as_ptr());
            copy_items.push((id, text));
        }
    }
    // 入口尾部附平均延迟：分别取 v4/v6 连通样本均值（无样本显 ×），v4 填充制造分隔。
    let v4_avg = avg_ms(hist.iter().filter(|h| h.v4 == Outcome::Up).filter_map(|h| h.v4_ms));
    let v6_avg = avg_ms(hist.iter().filter(|h| h.v6 == Outcome::Up).filter_map(|h| h.v6_ms));
    drop(hist);
    let label = format!("探测历史 平均：IPv4 {:<6}  IPv6 {}", v4_avg, v6_avg);
    let w = wide(&label);
    AppendMenuW(parent, MF_POPUP, hist_menu as usize, w.as_ptr());
    hist_menu
}

fn outcome_text(o: Outcome) -> &'static str {
    match o {
        Outcome::Up => "连通",
        Outcome::Down => "不通",
        Outcome::NoFamily => "无记录",
    }
}

/// 取回显的公网 IP；无则 None。
fn echo_ip(e: &Option<Echo>) -> Option<String> {
    e.as_ref().and_then(|e| e.ip.clone())
}

/// 取回显的位置；无则 None。
fn echo_loc(e: &Option<Echo>) -> Option<String> {
    e.as_ref().and_then(|e| e.location.clone())
}

/// 位置按 "/" 分段，最多保留 max_seg 段，避免截到一半的难看字符串。
fn trim_loc(loc: &str, max_seg: usize) -> String {
    let segs: Vec<&str> = loc.split('/').collect();
    if segs.len() <= max_seg {
        return loc.to_string();
    }
    segs[..max_seg].join("/")
}

/// IPv6 按节压缩显示：stage 0=完整；1=前2节...后2节；2=前2节...后1节；3=前1节...后1节。
/// 例：240e:323:f76:901:cca3:9f11:5dd0:5ae2 → 240e:323...5dd0:5ae2 → 240e:323...5ae2 → 240e...5ae2。
/// 不含 ":"（非 IPv6）、已含 "::"（紧凑形式）或节数不够压的原样返回。
fn compress_v6(ip: &str, stage: usize) -> String {
    let (head, tail) = match stage {
        0 => return ip.to_string(),
        1 => (2usize, 2usize),
        2 => (2, 1),
        _ => (1, 1),
    };
    if !ip.contains(':') || ip.contains("::") {
        return ip.to_string();
    }
    let segs: Vec<&str> = ip.split(':').collect();
    if segs.len() <= head + tail {
        return ip.to_string();
    }
    format!(
        "{}...{}",
        segs[..head].join(":"),
        segs[segs.len() - tail..].join(":")
    )
}

/// 组装一个网络块（本地 / 海外）的显示行：标题（带延迟）/ 位置 / IPv4 / IPv6，每行一条、无说明文字。
/// 哪一族不通，该行就显「IPv4不通」「IPv6不通」（无记录显「无记录」）；
/// 两族都不通时返回 None，由调用方改用单行「{name}网络不通」。
/// ms 为最近一次探测的组延迟（毫秒），有值时标题行显「{name} {ms}ms」；None 不显延迟。
/// v6_stage 为 IPv6 压缩档位（菜单用 0=完整）；max_seg 限制位置段数（tooltip 传 3，菜单传 usize::MAX 不裁）。
fn block_lines(
    name: &str,
    a: Outcome,
    b: Outcome,
    ea: &Option<Echo>,
    eb: &Option<Echo>,
    ms: Option<u32>,
    v6_stage: usize,
    max_seg: usize,
) -> Option<Vec<String>> {
    if a != Outcome::Up && b != Outcome::Up {
        return None;
    }
    let mut lines: Vec<String> = vec![match ms {
        Some(m) => format!("{} {}ms", name, m),
        None => name.to_string(),
    }];
    // 位置优先取 IPv4 回显，其次 IPv6 回显；都没有就不占行。
    if let Some(loc) = echo_loc(ea).or_else(|| echo_loc(eb)) {
        lines.push(trim_loc(&loc, max_seg));
    }
    lines.push(match a {
        Outcome::Up => echo_ip(ea).unwrap_or_else(|| "—".to_string()),
        _ => format!("IPv4{}", outcome_text(a)),
    });
    lines.push(match b {
        Outcome::Up => {
            let ip = echo_ip(eb).unwrap_or_else(|| "—".to_string());
            compress_v6(&ip, v6_stage)
        }
        _ => format!("IPv6{}", outcome_text(b)),
    });
    Some(lines)
}

/// 把两块拼成完整文本：块间空行分隔；不通的块用单行「{name}网络不通」。
fn assemble(round: &Round, lv_stage: usize, ov_stage: usize, max_seg: usize) -> String {
    let mut parts: Vec<String> = Vec::new();
    for (name, g, stage) in [
        ("本地", &round.local, lv_stage),
        ("海外", &round.google, ov_stage),
    ] {
        match block_lines(name, g.v4, g.v6, &g.echo4, &g.echo6, g.ms, stage, max_seg) {
            Some(lines) => parts.push(lines.join("\n")),
            None => parts.push(format!("{}网络不通", name)),
        }
    }
    parts.join("\n\n")
}

/// 组装悬停提示（≤127 字符，szTip 上限）：只显示信息（标题/位置/IP），位置最多显 3 段
/// （国家/省/市，与示例一致）；IPv6 超长时按节压缩。枚举全部压缩档位组合，取不超限
/// 且显示字符最多的一版（字符数相同时优先压缩本地，与示例一致）；IPv6 已压到最小
/// 仍超限才继续裁位置段数，最终兜底由 set_tip 截断。
fn build_tooltip(round: &Round) -> String {
    let mut best: Option<(usize, usize, String)> = None; // (字符数, 本地档位, 文本)
    for lv in 0..4 {
        for ov in 0..4 {
            let t = assemble(round, lv, ov, 3);
            let n = t.chars().count();
            if n > 127 {
                continue;
            }
            let better = match &best {
                None => true,
                Some((bn, blv, _)) => n > *bn || (n == *bn && lv > *blv),
            };
            if better {
                best = Some((n, lv, t));
            }
        }
    }
    if let Some((_, _, t)) = best {
        return t;
    }
    // 兜底：IPv6 已最小压缩仍超长 → 位置逐档裁剪。
    for max_seg in [2usize, 1] {
        let t = assemble(round, 3, 3, max_seg);
        if t.chars().count() <= 127 {
            return t;
        }
    }
    assemble(round, 3, 3, usize::MAX)
}

/// 把文本复制到剪贴板（CF_UNICODETEXT）。剪贴板被其他进程临时占用时重试几次，
/// 仍失败则静默放弃（不打扰用户）。
fn copy_to_clipboard(text: &str) {
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    for attempt in 0..3 {
        if unsafe { copy_once(&utf16) } {
            return;
        }
        if attempt < 2 {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

unsafe fn copy_once(utf16: &[u16]) -> bool {
    if OpenClipboard(0) == 0 {
        return false;
    }
    let mut ok = EmptyClipboard() != 0;
    let mem = if ok {
        GlobalAlloc(GMEM_MOVEABLE, utf16.len() * 2)
    } else {
        0
    };
    if ok && mem == 0 {
        ok = false;
    }
    if ok {
        let ptr = GlobalLock(mem);
        if ptr.is_null() {
            GlobalFree(mem);
            ok = false;
        } else {
            std::ptr::copy_nonoverlapping(
                utf16.as_ptr() as *const u8,
                ptr as *mut u8,
                utf16.len() * 2,
            );
            GlobalUnlock(mem);
            ok = SetClipboardData(CF_UNICODETEXT, mem) != 0;
            if !ok {
                GlobalFree(mem); // 设置失败时所有权未交给系统，需自行释放
            }
        }
    }
    CloseClipboard();
    ok
}

/// 开机自启动：HKCU\Software\Microsoft\Windows\CurrentVersion\Run 下的 net-tray 值，
/// 指向当前 exe（带引号写入，兼容含空格路径）。查询是否开启（值是否存在）。
fn autostart_enabled() -> bool {
    unsafe {
        let mut hkey: isize = 0;
        let sub = wide(RUN_KEY_PATH);
        let name = wide(RUN_VALUE_NAME);
        let orc = RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey);
        if orc != 0 {
            diag_log(&format!(
                "autostart query: RegOpenKeyExW rc={} lasterr={}",
                orc,
                GetLastError()
            ));
            return false;
        }
        // data 传 NULL 只查存在性：ERROR_SUCCESS=值存在，2(ERROR_FILE_NOT_FOUND)=不存在
        let rc = RegQueryValueExW(
            hkey,
            name.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        RegCloseKey(hkey);
        rc == 0
    }
}

/// 权限受限探针：以写权限（KEY_SET_VALUE）打开 Run 键。
/// 本机安全组件拦截未签名 exe 对 Run 键的操作（写打开 rc=5），且值级读取被
/// 可见性过滤（值存在也返回 ERROR_FILE_NOT_FOUND），单看读侧无法区分「未设置」
/// 与「读取被拒」；写打开被拒是同一受限环境的可靠信号。返回 true=受限。
/// 不打日志：菜单每次右键都建，避免刷爆 diag。
fn autostart_restricted() -> bool {
    unsafe {
        let mut hkey: isize = 0;
        let sub = wide(RUN_KEY_PATH);
        let rc = RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_SET_VALUE, &mut hkey);
        if rc == 0 {
            RegCloseKey(hkey);
            false
        } else {
            true
        }
    }
}

/// 设置/清除开机自启动：写入或删除 net-tray 值。返回操作是否成功。
fn autostart_set(enable: bool) -> bool {
    unsafe {
        let mut hkey: isize = 0;
        let sub = wide(RUN_KEY_PATH);
        let name = wide(RUN_VALUE_NAME);
        let orc = RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_SET_VALUE, &mut hkey);
        if orc != 0 {
            diag_log(&format!(
                "autostart set({}): RegOpenKeyExW rc={} lasterr={}",
                enable,
                orc,
                GetLastError()
            ));
            return false;
        }
        let rc = if enable {
            match std::env::current_exe() {
                Ok(p) => {
                    let quoted = format!("\"{}\"", p.display());
                    let v = wide(&quoted); // wide() 自带 NUL 结尾
                    let bytes: Vec<u8> = v.iter().flat_map(|u| u.to_le_bytes()).collect();
                    RegSetValueExW(
                        hkey,
                        name.as_ptr(),
                        std::ptr::null_mut(),
                        REG_SZ,
                        bytes.as_ptr(),
                        bytes.len() as u32,
                    )
                }
                Err(_) => -1,
            }
        } else {
            let rc = RegDeleteValueW(hkey, name.as_ptr());
            if rc == 2 {
                0
            } else {
                rc
            } // 值不存在视为成功（幂等）
        };
        RegCloseKey(hkey);
        if rc != 0 {
            diag_log(&format!(
                "autostart set({}): op rc={} lasterr={}",
                enable,
                rc,
                GetLastError()
            ));
        }
        rc == 0
    }
}

/// 诊断信息写入 exe 同目录日志文件（排查托盘注册问题用）
fn diag_log(s: &str) {
    use std::io::Write;
    if let Ok(exe) = std::env::current_exe() {
        let p = exe.with_file_name("net-tray-diag.log");
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let _ = writeln!(f, "[{}] {}", beijing_time(t), s);
        }
    }
}

/// Unix epoch 秒 → 北京时间（UTC+8）"YYYY-MM-DD HH:MM:SS"。
/// 手写历法转换，不引入 chrono 依赖。
fn beijing_time(unix_secs: i64) -> String {
    let t = unix_secs + 8 * 3600;
    let days = t.div_euclid(86400);
    let sod = t.rem_euclid(86400);
    let (year, month, day) = days_to_civil(days);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        year,
        month,
        day,
        sod / 3600,
        (sod / 60) % 60,
        sod % 60
    )
}

/// Howard Hinnant civil_from_days：1970-01-01 起的天数 → (年, 月, 日)。
fn days_to_civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

/// 重画托盘图标 + 提示文字（UI 线程调用）
unsafe fn update_tray(add: bool) {
    let g = G.get().unwrap();
    let probing = *g.probing.lock().unwrap();
    let round = g.last.lock().unwrap().clone();
    let notice = g.notice.lock().unwrap().clone();
    let ready = *g.ready.lock().unwrap();

    let (left, gangao_c, google_c) = if !ready {
        (icon::GRAY, icon::GRAY, icon::GRAY)
    } else {
        (
            color_of(round.local.v4, round.local.v6),
            color_of(round.gangao.v4, round.gangao.v6),
            color_of(round.google.v4, round.google.v6),
        )
    };
    // 探测圆点：本轮探测进行中（probing）或仍在「至少 1 秒」窗口内（now < dot_until）即显示。
    // 不叠加 !ready——否则首轮出结果后 ready 恒真，圆点再也不出现，用户根本看不到。
    let dot_show = probing || Instant::now() < *g.dot_until.lock().unwrap();
    let hicon = icon::make_icon(left, gangao_c, google_c, dot_show);
    if hicon == 0 {
        diag_log("make_icon: CreateIcon returned NULL");
    }

    let tip = if !notice.is_empty() {
        notice.clone()
    } else if probing && !ready {
        // 仅首轮（首次结果出来前）显示「检测中」；之后各轮检测沿用上一轮内容，不闪断。
        "网络检测中…".to_string()
    } else {
        build_tooltip(&round)
    };

    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = g.hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_APP + 1;
    nid.hIcon = hicon;
    set_tip(&mut nid, &tip);

    let msg = if add { NIM_ADD } else { NIM_MODIFY };
    let mut ret = Shell_NotifyIconW(msg, &nid);
    // 自愈：explorer 重启后 shell 丢掉本图标，NIM_MODIFY 会持续以 0x80004005（E_FAIL）
    // 失败且图标永不回来；失败时立即改用 NIM_ADD 重新注册（2026-12-27 真实事故：
    // explorer 21:01 重启、本进程 14:59 启动，此后每轮 NIM_MODIFY 均 E_FAIL）。
    let mut readded = false;
    if ret == 0 && !add {
        ret = Shell_NotifyIconW(NIM_ADD, &nid);
        readded = ret != 0;
    }
    if ret == 0 {
        let err = unsafe { GetLastError() };
        diag_log(&format!(
            "Shell_NotifyIconW msg={} FAILED err={} cbSize={} hIcon={} hWnd={}",
            msg, err, nid.cbSize, nid.hIcon, nid.hWnd
        ));
    } else if add || readded {
        diag_log(&format!(
            "Shell_NotifyIconW NIM_ADD {} cbSize={} hIcon={} hWnd={}",
            if readded && !add { "re-register OK (icon was lost)" } else { "OK" },
            nid.cbSize, nid.hIcon, nid.hWnd
        ));
    }

    let old = std::mem::replace(&mut *g.old_icon.lock().unwrap(), hicon);
    if !add && old != 0 {
        DestroyIcon(old);
    }
}

/// 「立即刷新」触发逻辑（右键菜单 id=1 与托盘左键共用）：探测进行中点击
/// 不予反应（不置标志），本轮照常跑完、之后按正常间隔走下一轮；仅在两轮
/// 间的休眠期点击才提前叫醒、立即开始下一轮。
fn trigger_refresh_now() {
    let probing = *G.get().unwrap().probing.lock().unwrap();
    if !probing {
        REFRESH.store(true, Ordering::Relaxed);
    }
}

extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe fn handle(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        // 托盘图标回调（uCallbackMessage == WM_APP+1 == WM_UPDATE）把鼠标事件放在
        // lParam 里；内部 PostMessage(WM_UPDATE, 0, 0) 的 lParam==0 表示「重画图标」。
        let msg = if msg == WM_UPDATE && lparam != 0 { lparam as u32 } else { msg };
        match msg {
        WM_UPDATE => {
            update_tray(false);
            0
        }
        // 托盘左键：与菜单「立即刷新」同一触发逻辑（见 trigger_refresh_now）。
        WM_LBUTTONUP => {
            trigger_refresh_now();
            0
        }
        WM_RBUTTONUP => {
            let g = G.get().unwrap();
            let ready = *g.ready.lock().unwrap();
            let round = g.last.lock().unwrap().clone();
            let menu = CreatePopupMenu();
            // 信息区：本地 / 港澳台 / Google 等特殊网络 三块；IPv6 完整不压缩；每行可点击复制到剪贴板。
            // 每组信息行底部挂该组「探测历史」子菜单（最近 10 次+平均延迟）。
            let mut copy_items: Vec<(usize, String)> = Vec::new();
            let mut hist_menus: Vec<HMENU> = Vec::new();
            let mut next_id = 100usize;
            if ready {
                let mut first = true;
                for (name, grp, hist_ref, base_id) in [
                    ("本地", &round.local, &g.local_hist, 300usize),
                    ("港澳台", &round.gangao, &g.gangao_hist, 400),
                    ("Google等特殊网络", &round.google, &g.google_hist, 200),
                ] {
                    if !first {
                        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                    }
                    first = false;
                    let lines = match block_lines(name, grp.v4, grp.v6, &grp.echo4, &grp.echo6, grp.ms, 0, usize::MAX) {
                        Some(lines) => lines,
                        None => vec![format!("{}网络不通", name)],
                    };
                    for text in lines {
                        let w = wide(&text);
                        AppendMenuW(menu, MF_STRING, next_id, w.as_ptr());
                        copy_items.push((next_id, text));
                        next_id += 1;
                    }
                    // 探测历史子菜单：挂在本组信息行底部；行 ID 各占一段复用点击复制机制。
                    hist_menus.push(add_hist_submenu(menu, hist_ref, base_id, &mut copy_items));
                }
            } else {
                let w = wide("检测中…");
                AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, w.as_ptr());
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            let w = wide("立即刷新（左键点图标可立即刷新）");
            AppendMenuW(menu, MF_STRING, 1, w.as_ptr());
            let w = wide("立刻从 itdog 更新检测地址");
            AppendMenuW(menu, MF_STRING, 2, w.as_ptr());
            let w = wide("打开配置文件（配置文件修改后会自动生效）");
            AppendMenuW(menu, MF_STRING, 3, w.as_ptr());
            // 仅显示信息行（正常文本、点击无动作）：建菜单时实时读配置；菜单每次右键
            // 重建，配置文件里改了 interval/timeout 后再开菜单即显示新秒数。
            let menu_cfg = config::load();
            let info = format!(
                "轮询探测间隔 {} 秒，探测超时 {} 秒",
                menu_cfg.interval_secs,
                fmt_secs(menu_cfg.timeout_ms)
            );
            let w = wide(&info);
            AppendMenuW(menu, MF_STRING, 7, w.as_ptr());
            // 自动更新检测地址开关：建菜单时实时读配置显示当前状态，点击翻转
            let hourly_on = menu_cfg.auto_sync_hourly;
            let w = wide(if hourly_on {
                "自动更新检测地址：已开启（每小时更新）"
            } else {
                "自动更新检测地址：未开启"
            });
            AppendMenuW(menu, MF_STRING, 6, w.as_ptr());
            // 开机自启动开关：建菜单时实时查注册表，显示当前状态。
            // 权限受限（Run 键读取被可见性过滤+写入被拒）时无法可靠读出
            // 已开启/未开启，整行改为显示权限受限，引导手动添加自启动。
            let auto_on = autostart_enabled();
            let restricted = !auto_on && autostart_restricted();
            let w = wide(if auto_on {
                "开机自启动：已开启"
            } else if restricted {
                "开机自启动：权限受限（请手动添加自启动）"
            } else {
                "开机自启动：未开启"
            });
            AppendMenuW(menu, MF_STRING, 5, w.as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            let w = wide("退出");
            AppendMenuW(menu, MF_STRING, 4, w.as_ptr());

            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            SetForegroundWindow(hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null_mut(),
            );
            for hm in hist_menus {
                DestroyMenu(hm);
            }
            DestroyMenu(menu);

            if cmd >= 100 {
                // 点了信息行：把该行文本复制到剪贴板。
                if let Some((_, text)) = copy_items.iter().find(|(i, _)| *i == cmd as usize) {
                    copy_to_clipboard(text);
                }
            } else {
                match cmd {
                    1 => {
                        // 「立即刷新」：与托盘左键共用触发逻辑。
                        trigger_refresh_now();
                    }
                    2 => {
                        std::thread::spawn(|| {
                            let mut cfg = config::load();
                            let result = itdog::sync_into_config(&mut cfg);
                            let _ = config::save(&cfg);
                            REFRESH.store(true, Ordering::Relaxed);
                            let w = wide(result);
                            let t = wide("itdog 地址更新");
                            unsafe { MessageBoxW(0, w.as_ptr(), t.as_ptr(), 0x40) }; // MB_ICONINFORMATION
                        });
                    }
                    3 => {
                        let cfg = config::load();
                        let _ = config::save(&cfg);
                        let path = config::path();
                        let w = wide(&path.to_string_lossy());
                        let op = wide("open");
                        ShellExecuteW(0, op.as_ptr(), w.as_ptr(), std::ptr::null(), std::ptr::null(), 1);
                    }
                    4 => {
                        DestroyWindow(hwnd);
                    }
                    5 => {
                        // 开机自启动切换：翻转当前状态写 HKCU Run 键；
                        // 成功不弹窗（下次开菜单时菜单文本即新状态），失败才提示。
                        let now_on = !autostart_enabled();
                        let ok = autostart_set(now_on);
                        diag_log(&format!(
                            "开机自启动切换 → {}（{}）",
                            if now_on { "已开启" } else { "已关闭" },
                            if ok { "成功" } else { "失败" }
                        ));
                        if !ok {
                            let w = wide("写入注册表失败，请检查权限");
                            let t = wide("net-tray");
                            unsafe { MessageBoxW(0, w.as_ptr(), t.as_ptr(), 0x10) }; // MB_ICONERROR
                        }
                    }
                    6 => {
                        // 自动更新检测地址切换：翻转并持久化；worker_loop 热加载后生效。
                        let mut cfg = config::load();
                        cfg.auto_sync_hourly = !cfg.auto_sync_hourly;
                        let now_on = cfg.auto_sync_hourly;
                        let ok = config::save(&cfg).is_ok();
                        diag_log(&format!(
                            "自动更新检测地址切换 → {}（{}）",
                            if now_on { "已开启" } else { "已关闭" },
                            if ok { "成功" } else { "失败" }
                        ));
                        if !ok {
                            let w = wide("保存配置文件失败，请检查权限");
                            let t = wide("net-tray");
                            unsafe { MessageBoxW(0, w.as_ptr(), t.as_ptr(), 0x10) }; // MB_ICONERROR
                        }
                    }
                    _ => {}
                }
            }
            0
        }
        WM_DESTROY => {
            let g = G.get().unwrap();
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = g.hwnd;
            nid.uID = 1;
            Shell_NotifyIconW(NIM_DELETE, &nid);
            let old = *g.old_icon.lock().unwrap();
            if old != 0 {
                DestroyIcon(old);
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
    unsafe { handle(hwnd, msg, wparam, lparam) }
}

extern "system" {
    fn MessageBoxW(hwnd: HWND, text: *const u16, caption: *const u16, flags: u32) -> i32;
}

/// 每小时自动同步 itdog 检测地址：后台执行；成功保存新地址并触发立即刷新，
/// 失败保持当前检测地址并记 diag 日志。不弹窗（每小时后台同步不打扰用户）。
fn hourly_sync() {
    diag_log("每小时自动同步 itdog 检测地址：开始");
    let mut cfg = config::load();
    let result = itdog::sync_into_config(&mut cfg);
    let saved = config::save(&cfg).is_ok();
    diag_log(&format!(
        "每小时自动同步 itdog 检测地址：{}（保存{}）",
        result,
        if saved { "成功" } else { "失败" }
    ));
    REFRESH.store(true, Ordering::Relaxed);
    SYNC_BUSY.store(false, Ordering::Relaxed);
}

fn worker_loop() {
    let g = G.get().unwrap();
    let mut cfg = config::load(); // 首次读取（文件缺失时写默认文件）
    // 每小时自动同步的下一次到期时刻（开启时排定，关闭时清空）
    let mut next_sync: Option<Instant> = None;
    // 状态翻转快速收敛窗口：窗口内轮询间隔收紧到 ≤10s（代理开关/网络切换等
    // 场景下不再等满整个 interval 才反映变化），窗口到期自动恢复正常间隔。
    let mut fast_until: Option<Instant> = None;
    let mut first_round = true;
    loop {
        // 每轮轮询前检测配置文件变化：语义比对，确有改变才重读应用
        //（轮询间隔/超时/检测地址都按新配置生效）；文件缺失或 JSON 损坏 →
        // 保持当前配置，不回落默认、不动用户文件。
        if let Some(new_cfg) = config::load_strict() {
            if new_cfg != cfg {
                diag_log(&format!(
                    "配置变更 → 已应用: interval={}s timeout={}ms local=[{}] gangao=[{}] google=[{}]",
                    new_cfg.interval_secs,
                    new_cfg.timeout_ms,
                    new_cfg.local.join(","),
                    new_cfg.gangao.join(","),
                    new_cfg.google.join(",")
                ));
                cfg = new_cfg;
                fast_until = None;
            }
        }
        // 每小时自动同步：开启时排定到期时刻（距现在 1 小时）；关闭即清空，防止误同步。
        if cfg.auto_sync_hourly {
            if next_sync.is_none() {
                next_sync = Some(Instant::now() + Duration::from_secs(3600));
            }
        } else {
            next_sync = None;
        }
        {
            let mut probing = g.probing.lock().unwrap();
            *probing = true;
            // 圆点每轮至少显示 1 秒：即便本轮很快结束，也要等到 dot_until 才消失。
            let mut dot_until = g.dot_until.lock().unwrap();
            *dot_until = Instant::now() + Duration::from_secs(1);
        }
        unsafe { PostMessageW(g.hwnd, WM_UPDATE, 0, 0) };

        let t = Duration::from_millis(cfg.timeout_ms);
        let round = probe::run_round(&cfg.local, &cfg.gangao, &cfg.google, t);

        // 任一分组任一 family 的判定与上一轮不同 = 状态翻转（代理开关、网络
        // 切换等）：开启 2 分钟快速收敛窗口，让颜色变化在 ~10s 级落地，
        // 而不是等满一个 30s 间隔（用户观感：网页即时变红、托盘慢一分钟）。
        if first_round {
            first_round = false;
        } else {
            let last = g.last.lock().unwrap();
            let changed = (last.local.v4 as u8) != (round.local.v4 as u8)
                || (last.local.v6 as u8) != (round.local.v6 as u8)
                || (last.gangao.v4 as u8) != (round.gangao.v4 as u8)
                || (last.gangao.v6 as u8) != (round.gangao.v6 as u8)
                || (last.google.v4 as u8) != (round.google.v4 as u8)
                || (last.google.v6 as u8) != (round.google.v6 as u8);
            drop(last);
            if changed {
                fast_until = Some(Instant::now() + Duration::from_secs(120));
            }
        }

        // 三组探测历史：各环形缓冲保留最近 10 次（最新在尾部）。
        {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let full = beijing_time(t);
            let hms = full[11..].to_string(); // "YYYY-MM-DD " 占 11 字符，取 HH:MM:SS
            for (hist, grp) in [
                (&g.local_hist, &round.local),
                (&g.gangao_hist, &round.gangao),
                (&g.google_hist, &round.google),
            ] {
                let mut hist = hist.lock().unwrap();
                hist.push_back(ProbeHist {
                    hms: hms.clone(),
                    v4: grp.v4,
                    v6: grp.v6,
                    v4_ms: grp.v4_ms,
                    v6_ms: grp.v6_ms,
                });
                while hist.len() > 10 {
                    hist.pop_front();
                }
            }
        }

        {
            let mut last = g.last.lock().unwrap();
            *last = round;
            let mut ready = g.ready.lock().unwrap();
            *ready = true;
            let mut probing = g.probing.lock().unwrap();
            *probing = false;
        }
        // 圆点不足 1 秒就结束本轮时，排定到期再刷一次让它消失（否则会滞留到下一轮）。
        let dot_until = *g.dot_until.lock().unwrap();
        let now = Instant::now();
        if dot_until > now {
            let hwnd = g.hwnd;
            std::thread::spawn(move || {
                std::thread::sleep(dot_until - now);
                unsafe { PostMessageW(hwnd, WM_UPDATE, 0, 0) };
            });
        }
        unsafe { PostMessageW(g.hwnd, WM_UPDATE, 0, 0) };

        // 分片休眠（1 秒粒度），便于响应「立即刷新」；
        // 原先每 500ms 减 1，实际间隔只有配置值一半（30s 配置跑成 15s），已按秒修正。
        let base = cfg.interval_secs.max(1);
        let fast = matches!(fast_until, Some(fu) if Instant::now() < fu);
        let mut remain = if fast { base.min(10) } else { base };
        while remain > 0 {
            std::thread::sleep(Duration::from_secs(1));
            remain = remain.saturating_sub(1);
            // 每小时自动同步到期：排下一轮（1 小时后）并后台同步，同步本身不阻塞检测。
            if let Some(dl) = next_sync {
                if Instant::now() >= dl {
                    next_sync = Some(Instant::now() + Duration::from_secs(3600));
                    if !SYNC_BUSY.swap(true, Ordering::Relaxed) {
                        std::thread::spawn(hourly_sync);
                    }
                }
            }
            if REFRESH.swap(false, Ordering::Relaxed) {
                break;
            }
        }
        REFRESH.store(false, Ordering::Relaxed);
    }
}

fn gui_main() -> i32 {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let class_name = wide("NetTrayMsgWindow");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: wnd_proc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: 0,
            hCursor: 0,
            hbrBackground: 0,
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: 0,
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            0,
            hinst,
            std::ptr::null_mut(),
        );
        if hwnd == 0 {
            return 1;
        }
        G.set(Globals {
            hwnd,
            last: Mutex::new(Round {
                local: GroupResult { v4: Outcome::NoFamily, v6: Outcome::NoFamily, echo4: None, echo6: None, ms: None, v4_ms: None, v6_ms: None },
                gangao: GroupResult { v4: Outcome::NoFamily, v6: Outcome::NoFamily, echo4: None, echo6: None, ms: None, v4_ms: None, v6_ms: None },
                google: GroupResult { v4: Outcome::NoFamily, v6: Outcome::NoFamily, echo4: None, echo6: None, ms: None, v4_ms: None, v6_ms: None },
            }),
            probing: Mutex::new(true),
            ready: Mutex::new(false),
            dot_until: Mutex::new(Instant::now()),
            old_icon: Mutex::new(0),
            notice: Mutex::new(String::new()),
            local_hist: Mutex::new(std::collections::VecDeque::new()),
            gangao_hist: Mutex::new(std::collections::VecDeque::new()),
            google_hist: Mutex::new(std::collections::VecDeque::new()),
        })
        .ok();
        update_tray(true);

        std::thread::spawn(worker_loop);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        0
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // 开机自启动命令行管理（与右键菜单开关同一套注册表操作，便于脚本化与验证）：
    //   --autostart        查询当前状态（等价 status）
    //   --autostart on     开启（登录 Windows 后自动运行）
    //   --autostart off    关闭
    if let Some(pos) = args.iter().position(|a| a == "--autostart") {
        let mode = args.get(pos + 1).map(|s| s.as_str()).unwrap_or("status");
        match mode {
            "on" | "off" => {
                let enable = mode == "on";
                if autostart_set(enable) {
                    println!("开机自启动：{}", if enable { "已开启" } else { "已关闭" });
                } else {
                    eprintln!("设置开机自启动失败（注册表写入被拒）");
                    std::process::exit(1);
                }
            }
            _ => {
                println!(
                    "开机自启动：{}",
                    if autostart_enabled() { "已开启" } else { "未开启" }
                );
            }
        }
        return;
    }

    // 注册表诊断：逐级、逐权限测试打开 Run 键的返回码（排查自启动写入被拒）
    if args.iter().any(|a| a == "--regtest") {
        unsafe {
            // 先打印本进程令牌：用户 SID + 完整性级别（排查受限令牌）
            let mut token: isize = 0;
            if OpenProcessToken(-1, 0x1000, &mut token) != 0 {
                // PROCESS_QUERY_LIMITED_INFORMATION=0x1000；-1=当前进程伪句柄
                let mut len = 0u32;
                GetTokenInformation(token, 1, std::ptr::null_mut(), 0, &mut len); // TokenUser
                let mut buf = vec![0u8; len as usize];
                if GetTokenInformation(token, 1, buf.as_mut_ptr(), len, &mut len) != 0 {
                    let sid = *(buf.as_ptr() as *const *const u8);
                    let mut s_str: *mut u16 = std::ptr::null_mut();
                    if ConvertSidToStringSidW(sid, &mut s_str) != 0 {
                        let mut s = String::new();
                        let mut p = s_str;
                        while *p != 0 {
                            s.push(char::from_u32(*p as u32).unwrap_or('?'));
                            p = p.add(1);
                        }
                        println!("TokenUser: {}", s);
                        LocalFree(s_str as isize);
                    }
                }
                let mut len2 = 0u32;
                GetTokenInformation(token, 25, std::ptr::null_mut(), 0, &mut len2); // IntegrityLevel
                let mut buf2 = vec![0u8; len2 as usize];
                if GetTokenInformation(token, 25, buf2.as_mut_ptr(), len2, &mut len2) != 0 {
                    let sid = *(buf2.as_ptr() as *const *const u8);
                    let count = *sid.add(1) as usize;
                    let rid = *(sid.add(8 + 4 * (count - 1)) as *const u32);
                    println!(
                        "Integrity: {:#x} ({})",
                        rid,
                        match rid {
                            0x1000 => "Low",
                            0x2000 => "Medium",
                            0x3000 => "High",
                            _ => "?",
                        }
                    );
                }
            } else {
                println!("OpenProcessToken failed lasterr={}", GetLastError());
            }
            let mut hkey: isize = 0;
            let cases: [(&str, &str, u32); 5] = [
                ("Run QUERY", RUN_KEY_PATH, KEY_QUERY_VALUE),
                ("Run SET", RUN_KEY_PATH, KEY_SET_VALUE),
                ("Run ALL", RUN_KEY_PATH, 0x000F_003F),
                ("Microsoft SET", "Software\\Microsoft", KEY_SET_VALUE),
                ("CurrentVersion SET", "Software\\Microsoft\\Windows\\CurrentVersion", KEY_SET_VALUE),
            ];
            for (label, path, access) in cases {
                let sub = wide(path);
                let rc = RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, access, &mut hkey);
                println!("{} mask={:#06x} -> rc={}", label, access, rc);
                if rc == 0 {
                    RegCloseKey(hkey);
                }
            }
        }
        return;
    }

    // 诊断：受限环境下 reg.exe 子进程写入与 Startup 目录文件写是否可用
    if args.iter().any(|a| a == "--spawnreg") {
        let st = std::process::Command::new("reg.exe")
            .args([
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "net-tray-spawntest",
                "/t",
                "REG_SZ",
                "/d",
                "test",
                "/f",
            ])
            .status();
        println!("child reg add: {:?}", st);
        let appdata = std::env::var("APPDATA").unwrap_or_default();
        let startup = format!(r"{}\Microsoft\Windows\Start Menu\Programs\Startup", appdata);
        let test_file = format!(r"{}\nt-tray-write-test.txt", startup);
        let fw = std::fs::write(&test_file, b"x");
        println!("startup dir write: {:?}", fw.is_ok());
        if fw.is_ok() {
            let _ = std::fs::remove_file(&test_file);
        }
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--dump-icon") {
        // 调试：把托盘图标（含探测圆点）渲染成 BMP 文件，核对圆点像素与位置。
        let out = args
            .get(pos + 1)
            .cloned()
            .unwrap_or_else(|| {
                std::env::temp_dir()
                    .join("net-tray-icon.bmp")
                    .to_string_lossy()
                    .to_string()
            });
        let (xor, and) = icon::icon_buffers(icon::GREEN, icon::YELLOW, icon::RED, true);
        let bmp = icon::bmp_bytes(&xor, &and);
        let _ = std::fs::write(&out, &bmp);
        eprintln!("图标已写入 {}", out);
        return;
    }

    if args.iter().any(|a| a == "--selftest") {
        let cfg = config::load();
        let report = probe::report_json(&cfg.local, &cfg.gangao, &cfg.google, cfg.interval_secs, cfg.timeout_ms);
        print!("{}", report);
        let out = args
            .iter()
            .position(|a| a == "--selftest")
            .and_then(|i| args.get(i + 1))
            .filter(|s| s.starts_with('-') == false)
            .map(|s| s.clone())
            .unwrap_or_else(|| {
                std::env::temp_dir()
                    .join("net-tray-selftest.json")
                    .to_string_lossy()
                    .to_string()
            });
        let _ = std::fs::write(&out, &report);
        eprintln!("报告已写入 {}", out);
        return;
    }

    if args.iter().any(|a| a == "--tooltip") {
        // 调试：跑一轮探测，打印组装好的悬停提示与字符数（核对排版与 127 上限）。
        let cfg = config::load();
        let t = Duration::from_millis(cfg.timeout_ms);
        let round = probe::run_round(&cfg.local, &cfg.gangao, &cfg.google, t);
        let tip = build_tooltip(&round);
        println!("{}", tip);
        println!("--- 字符数: {}（szTip 上限 127）---", tip.chars().count());
        return;
    }

    if args.iter().any(|a| a == "--menulines") {
        // 调试：跑一轮探测，打印右键菜单信息区将显示的行（与 tooltip 同顺序、IPv6 完整不压缩）。
        let cfg = config::load();
        let t = Duration::from_millis(cfg.timeout_ms);
        let round = probe::run_round(&cfg.local, &cfg.gangao, &cfg.google, t);
        for (name, g) in [
            ("本地", &round.local),
            ("港澳台", &round.gangao),
            ("Google等特殊网络", &round.google),
        ] {
            println!("---- {}", name);
            let lines = match block_lines(name, g.v4, g.v6, &g.echo4, &g.echo6, g.ms, 0, usize::MAX) {
                Some(lines) => lines,
                None => vec![format!("{}网络不通", name)],
            };
            for text in lines {
                println!("{}", text);
            }
        }
        return;
    }

    if args.iter().any(|a| a == "--synctest") {
        let mut cfg = config::load();
        let result = itdog::sync_into_config(&mut cfg);
        println!("{}", result);
        println!("本地检测地址：{}", cfg.local.join(", "));
        println!("港澳台海外检测地址：{}", cfg.gangao.join(", "));
        println!("Google等特殊网络检测地址：{}", cfg.google.join(", "));
        let _ = config::save(&cfg);
        return;
    }

    // 启动时自动同步 itdog 检测地址（auto_sync_itdog 可关）；后台跑，不阻塞界面。
    // auto_sync_hourly 开启时启动也立刻更新一次（后续每小时更新由 worker_loop 排期）；
    // 两开关同时开启只同步一次（地址来源相同）。
    let boot = config::load();
    if boot.auto_sync || boot.auto_sync_hourly {
        std::thread::spawn(|| {
            let mut cfg = config::load();
            let _ = itdog::sync_into_config(&mut cfg);
            let _ = config::save(&cfg);
            REFRESH.store(true, Ordering::Relaxed);
        });
    }
    std::process::exit(gui_main());
}
