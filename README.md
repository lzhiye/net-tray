# net-tray — Windows 托盘网络连通性监视器

Rust 单文件 exe，托盘图标实时显示本机到国内/海外的网络连通性。检测逻辑效仿 [itdog.cn/localhost](https://www.itdog.cn/localhost)。

## 图标含义

圆形图标分左右两半，中间一条 2px 透明缝：

| 半区 | 含义 |
|---|---|
| 左 | 本地网络（国内地址可达性） |
| 右 | 海外连接（海外地址可达性） |

每半区三态颜色：

- 🟢 绿 — IPv4 与 IPv6 均连通
- 🟡 黄 — 仅 IPv4 连通（IPv6 不通）
- 🔴 红 — IPv4/IPv6 均不通
- ⚪ 灰 — 尚未完成首轮检测

## 使用

双击 `net-tray.exe` 即可（不弹控制台窗口）。托盘图标上**右键**弹出菜单：

| 菜单项 | 作用 |
|---|---|
| 状态（置灰） | 当前本地/海外连通状态 |
| 立即刷新 | 马上触发一轮检测 |
| 立刻从 itdog 更新检测地址 | 手动从 itdog 抓取最新检测地址 |
| 打开配置文件（配置文件修改后会自动生效） | 用记事本打开 `net-tray.json` |
| 自动更新检测地址：已开启/未开启 | 切换每小时自动更新 itdog 检测地址（默认关闭） |
| 开机自启动：已开启/未开启 | 切换登录 Windows 时自动运行（写 HKCU Run） |
| 退出 | 结束进程 |

左键点击不触发刷新；手动刷新走右键菜单「立即刷新」。

## 配置文件

与 exe 同目录的 `net-tray.json`（portable，不写注册表）：

```json
{
  "_comment": "net-tray 配置。interval_secs=轮询间隔秒; timeout_ms=单次探测超时毫秒; auto_sync_itdog=启动时自动从 itdog.cn 同步检测地址; local/overseas=检测地址列表(可多个, 任一整类中任一地址连通即判该版本连通)",
  "interval_secs": 30,
  "timeout_ms": 5000,
  "auto_sync_itdog": true,
  "auto_sync_hourly": false,
  "local": ["https://test.itdog.cn", "https://ipv4.itdog.cn", "https://ipv6.itdog.cn"],
  "overseas": ["https://itdog.plus", "https://www.itdog.plus", "https://lvhai.org", "https://www.lvhai.org"]
}
```

- `local` / `overseas`：每类可配多个地址，**任一连通即判该类别对应 family 连通**（防单点误判）；也支持旧格式 `["url", ...]` 纯数组。
- `auto_sync_itdog`：启动时自动从 itdog 同步检测地址（首次运行会自动生成带注释的完整配置文件）。
- `auto_sync_hourly`：开启后每隔 1 小时自动从 itdog 更新一次检测地址（右键菜单「自动更新检测地址」可切换，默认关闭）。**软件启动时若该开关已开启，会立刻更新一次**；菜单开启的瞬间不立即更新，首次定时更新在 1 小时后；更新失败保持当前检测地址，可在 `net-tray-diag.log` 查看记录。
- 改完配置自动生效（每轮轮询前检测配置变化并应用，无需重启）；也可菜单「立刻从 itdog 更新检测地址」即时拉取。

## 检测原理

- 每轮对 `local` 与 `overseas` 各地址并发发起 HTTPS GET（TLS 由 schannel 走 Windows 系统证书库），连接成功即该地址 Up。
- 某组任一地址 Up → 该组对应 family 记为连通；全不通 → 不通。IPv4/IPv6 判定沿用 itdog 的探测地址分工（test/ipv4/ipv6.itdog.cn 等）。
- 检测结果只更新托盘图标，不弹任何通知。

## 命令行

```
net-tray.exe                 # 正常启动托盘
net-tray.exe --selftest [输出.json]   # 一次性检测并输出 JSON 报告（不常驻）
net-tray.exe --synctest      # 仅同步 itdog 检测地址并打印结果
```

## 构建

```
cargo build --release
```

需要 Rust stable-x86_64-pc-windows-msvc 工具链。产物 `target/release/net-tray.exe`。

## 资源占用（实测）

- exe 体积：约 250 KB
- 内存：约 15 MB（静态资源，无堆增长）
- CPU：30 秒轮询周期下平均 < 0.5%
- 线程：主线程消息循环 + 检测时临时并发任务，无后台常驻线程
