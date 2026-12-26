# net-tray — Windows 托盘网络连通性监视器

Rust 单文件 exe，托盘图标实时显示本机到国内（本地）、港澳台海外、以及 Google 等特殊网络（需翻墙）的连通性。检测逻辑效仿 [itdog.cn/localhost](https://www.itdog.cn/localhost)。

## 图标含义

32×32 方形图标，中间一条 2px 透明缝分为左右两半；右半再上下分成两段：

| 区段 | 含义 | 配置组 |
|---|---|---|
| 左半 | 本地网络（国内地址可达性） | `local` |
| 右半 · 上 | 港澳台海外（无需翻墙的海外可达性） | `gangao` |
| 右半 · 下 | Google 等特殊网络（需翻墙才可达） | `google` |

每个区段四种状态：

- 🟢 绿 — IPv4 与 IPv6 均连通
- 🟡 黄 — IPv4 / IPv6 仅其一连通
- 🔴 红 — IPv4 与 IPv6 均不通
- ⚪ 灰 — 尚未完成首轮检测

## 使用

双击 `net-tray.exe` 即可运行（不弹控制台窗口）。左键点击不触发刷新；**右键**托盘图标弹出菜单。

菜单上半部是**信息区**：本地 / 港澳台 / Google 等特殊网络 三块状态，每块显示该组的连通性、回显公网 IP、地理位置与延迟，IPv6 完整显示不压缩；**每一行可点击，把该行文本复制到剪贴板**。检测尚未完成时信息区显示「检测中…」。下半部是操作项：

| 菜单项 | 作用 |
|---|---|
| 立即刷新 | 马上触发一轮检测 |
| 立刻从 itdog 更新检测地址 | 手动从 itdog 抓取最新检测地址 |
| 打开配置文件（配置文件修改后会自动生效） | 用记事本打开 `net-tray.json` |
| 轮询探测间隔 X 秒，探测超时 Y 秒 | 信息行（只读，点击无动作）；建菜单时实时读配置，改完配置文件再开菜单即显新值 |
| 自动更新检测地址：已开启/未开启 | 切换每小时自动更新 itdog 检测地址（默认关闭） |
| 开机自启动：已开启/未开启/权限受限 | 切换登录 Windows 时自动运行（写 HKCU Run 键）；Run 键读写被安全策略拦截时显示「权限受限（请手动添加自启动）」 |
| 退出 | 结束进程 |

## 悬停提示

鼠标悬停托盘图标显示提示（≤127 字符）：给出「本地」与「海外」（海外即 `google` 组）两块回显信息——地理位置（国家/省/市，最多显示 3 段）与公网 IP；IPv6 过长时按节压缩。

## 配置文件

与 exe 同目录的 `net-tray.json`（portable，不写注册表/系统目录）。首次运行会自动生成带注释的完整配置文件；**修改后每轮轮询自动生效，无需重启**：

```json
{
  "_comment": "net-tray 配置。interval_secs=轮询间隔秒; timeout_ms=单次探测超时毫秒; auto_sync_itdog=启动时自动从 itdog.cn 同步检测地址; auto_sync_hourly=每小时自动从 itdog 同步一次检测地址; local/gangao/google=检测地址列表(local=本地, gangao=港澳台海外, google=需翻墙的 Google 等特殊网络; 每组地址并发探测, 按端点回显 JSON 的 version 字段判 v4/v6 连通)",
  "interval_secs": 30,
  "timeout_ms": 5000,
  "auto_sync_itdog": true,
  "auto_sync_hourly": false,
  "local": ["https://ipv4.itdog.cn", "https://ipv6.itdog.cn"],
  "gangao": ["https://itdog.plus", "https://www.itdog.plus"],
  "google": ["https://lvhai.org", "https://www.lvhai.org"]
}
```

### 检测地址分组

三组，每组可配多个地址，**组内所有地址并发探测**：

| 组 | 用途 | 默认地址 |
|---|---|---|
| `local` | 本地网络（国内可达性） | `ipv4.itdog.cn`（IPv4）、`ipv6.itdog.cn`（IPv6） |
| `gangao` | 港澳台海外（免翻墙） | `itdog.plus`（IPv4）、`www.itdog.plus`（IPv6） |
| `google` | Google 等特殊网络（需翻墙） | `lvhai.org`（IPv4）、`www.lvhai.org`（IPv6） |

- 每组支持两种写法：`["url", ...]` 纯数组，或 `{"urls": ["url", ...]}`；只接受 `http://` / `https://` 前缀的地址，自动去重。
- **向后兼容旧键 `overseas`**：旧配置若只有 `overseas`，仍会被识别为港澳台（`gangao`）组。
- 缺失字段用默认值；地址列表为空时用默认值。

### 其它字段

| 字段 | 默认 | 说明 |
|---|---|---|
| `interval_secs` | 30 | 轮询间隔（秒），钳制到 1–3600 |
| `timeout_ms` | 5000 | 单次探测超时（毫秒），钳制到 500–60000 |
| `auto_sync_itdog` | true | 启动时自动从 itdog.cn 同步检测地址 |
| `auto_sync_hourly` | false | 开启后每小时自动从 itdog 更新一次检测地址（右键菜单「自动更新检测地址」可切换） |

- **`auto_sync_hourly` 开启时，软件启动会立刻更新一次**；用菜单开启的瞬间不立即更新，首次定时更新在 1 小时后；更新失败保持当前检测地址，记录见同目录 `net-tray-diag.log`。
- 配置文件缺失或 JSON 解析失败时回落默认值（不覆盖用户文件）。

## 检测与判族逻辑

- 三组（`local` / `gangao` / `google`）每轮**并发**探测；每组内所有地址也**并发**发起 HTTPS GET（TLS 由 schannel 走 Windows 系统证书库）。
- **判族只看端点回显的标准 JSON**，不再做 DNS 解析参与判定——连通性与族选择交给系统栈和端点回显：
  - 解析每条连接的响应，`version` 字段为 `IPV4` → 该组 **IPv4** 记连通；为 `IPV6` → **IPv6** 记连通。
  - 非 JSON 响应（错误页等）**不计入任何一族**。
- **组内所有探测连接都超时 → 该组整体判不通**（IPv4/IPv6 均红）；组内无有效地址同样判不通。
- **组延迟**取组内最快成功（返回 JSON）连接的耗时，**v6 优先**：本组 v6 连通时显示 v6 的延迟，v6 不通时才显示 v4 的。（直连 = TCP 建立 ≈1 个 RTT，与 ping 同口径；经代理/TUN 代答时为整条 TLS 链路耗时。）
- 检测结果只更新托盘图标与悬停提示，**不弹任何通知**。

## 命令行

```
net-tray.exe                           # 正常启动托盘
net-tray.exe --selftest [输出.json]    # 一次性检测并输出 JSON 报告（不常驻）
net-tray.exe --synctest                # 仅同步 itdog 检测地址并打印结果
net-tray.exe --menulines               # 打印右键菜单信息区的三组状态行（调试，立即退出）
net-tray.exe --tooltip                 # 打印悬停提示文本（调试，立即退出）
```

调试旗标均执行完即退出，不常驻托盘、无副作用。

## 构建

```
cargo build --release
```

需要 Rust stable-x86_64-pc-windows-msvc 工具链。产物 `target/release/net-tray.exe`。

## 资源占用（实测）

- exe 体积：约 633 KB（647,680 字节，Release）
- 内存：约 15 MB（静态资源，无堆增长）
- CPU：30 秒轮询周期下平均 < 0.5%
- 线程：主线程消息循环 + 检测时临时并发任务，无后台常驻线程
