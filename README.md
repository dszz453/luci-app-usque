# luci-app-usque — Usque WARP 客户端（OpenWrt / LuCI）

参照 [usque-app](https://github.com/GeorgeXie2333/usque-app) v0.4.1（MIT）做的 OpenWrt 插件。
桌面版 Flutter 界面无法直接搬到路由器上，这里做成 LuCI 网页版：10 个页面（首页状态、通用、
代理、路由与分流、链式代理、节点订阅、场景、账号、诊断、设置）与功能一一对应原项目，
隧道接 Cloudflare WARP。

本仓库是 **MASQUE 版**（约 35 MB）：隧道默认走原版 MASQUE 引擎（Rust，QUIC / HTTP-3
接 WARP），WireGuard 原生隧道保留为备用，通用页可切换。两种隧道模式都在这一个包里。

## 打包内容（都在一个 ipk 里）

- LuCI 界面：首页、通用、代理、路由与分流、链式代理、节点订阅、场景、账号、诊断、设置
- UCI 配置 `/etc/config/usque`
- 服务脚本 `/etc/init.d/usque`（开机自启，默认不启用隧道）
- MASQUE 引擎（原版 Rust 引擎当库链接的路由器宿主，见下节）：
  - `usque-router`（引擎宿主守护进程，装在 `/usr/lib/usque/usque-engine`）
  - `usque-router-agent`（最小 OpenWrt agent：建 TUN、策略路由、MASQUE 直连出口租约）
  - 安装记录 `/etc/usque/install.json`（引擎二进制 SHA-256 绑定）
- 后台脚本（全部原创）：
  - `usque-control`：建隧道、策略路由（nftables/iptables）、DNS、本地代理、链式代理、节点测速、场景应用；MASQUE 模式下启停引擎守护进程并同步出口 IP 设置
  - `usque-warp`：注册 Consumer WARP 账号、绑 WARP+ License Key、导入 config.json
  - `usque-diag`：快速检查与 60 秒深度趋势
  - `usque-vpngate`：拉取 VPN Gate 节点列表、取指定节点的 OpenVPN 配置
  - `usque-deps`：一键安装可选组件
- rpcd ACL 与首次安装默认值

## MASQUE 引擎是怎么接进来的

上游引擎是桌面式拆分：特权 agent 负责 TUN/路由/DNS，引擎是数据平面，
两者用 Unix socket + protobuf 通信。路由器上没有 systemd-resolved、
NetworkManager、busctl，原版 agent 跑不起来，所以写了两个原创的 Rust
程序（`router/`，MIT），链接上游的库。另外上游代码只按 glibc 桌面目标
写，编 OpenWrt 的 musl 目标要打最小的类型补丁（3 个文件，见
`router/usque-ipc-musl.patch`，只改类型、不改行为；打补丁是用户
2026-12-28 明确同意的）：

- `usque-router`：把 `usque-engine` 当库用，注入一个文件 vault
  （`/etc/usque/vault`，0700 目录、0600 文件，存 WARP 私钥等），
  进程内调用引擎的控制接口做注册/连接/断开/状态，并提供一个 JSON
  Unix socket 给 `usque-control`。
- `usque-router-agent`：最小 OpenWrt agent，说上游 agent 协议
  （protocol version 3）：建 TUN（`usque`）、装 table 100 默认路由、
  fwmark 0x1 规则、直连出口租约（MASQUE/注册流量绑 WAN 口直出，
  不进隧道策略表）。不改系统 DNS（dnsmasq 继续服务 LAN），
  不装桌面版 nftables kill-switch（插件已有的 fwmark 规则继续做
  LAN 流量的执行层）。

认证方式与上游相反：上游 agent 拒绝 root 引擎；路由器只有 root，
所以本插件的 agent 要求对端 uid=0，且可执行文件路径与 SHA-256
必须与 `/etc/usque/install.json` 的记录一致。

## 安装（x86_64 路由器，OpenWrt 24.10）

```sh
opkg install luci-app-usque_0.4.1-1-masque_all.ipk
```

依赖已经打进包里了，离线也能装：装完插件后，后台会自动装内置依赖包
（`/usr/share/usque/bundles/`，见下节）；设置页也有「安装内置依赖包」
按钮，手动点一下就行。已装过的会自动跳过。

装完在 LuCI → 服务 → Usque WARP。

## 内置依赖包（OpenWrt 24.10.8，x86_64）

包里自带 59 个官方软件源的依赖包（约 20 MB），从 OpenWrt 24.10.8 的
base / luci / packages / routing 软件源和内核模块源取的，包含：

- 主隧道必需：`luci-base wireguard-tools kmod-wireguard curl jq ip-full`
  及它们的全部依赖（libcurl、libopenssl、libnl、ucode、rpcd 等）
- 可选组件：`openvpn-openssl microsocks tinyproxy sing-box https-dns-proxy`
  及它们的全部依赖（含 sing-box，约 15 MB）

注意：内核模块（`kmod-wireguard` 等）是按 24.10.8 的内核 6.6.144 编的，
只有路由器正好跑这个内核版本才能装；版本不对安装脚本会自动跳过，
主隧道也就起不来——这时要么升级路由器到 24.10.8，要么从软件源装对应
内核的 `kmod-wireguard`。其他用户态包不受内核版本影响。

## 使用

1. 通用页选隧道模式：MASQUE（默认，原版引擎）或 WireGuard（原生备用）。
   MASQUE 模式首次启动时引擎会自动注册 WARP 身份（密钥存在
   `/etc/usque/vault`，仅 root 可读）；也可以在命令行跑
   `usque-control masque-register` 手动注册。
2. 通用页 → MASQUE 出口 IP 选择：自动（引擎观测选择）或手动指定
   Cloudflare 边缘 IPv4 / IPv6 / 端口 / SNI；也可以选预设出口地区
   （us / de / fi / nl / gb / my，IPv6，解析
   `<地区>.v6.<套餐>.orangesky.dev`）。手动 IP 是 MASQUE 会话要连接的
   边缘地址，不是 WARP 分配给你的出口地址；WARP 分配的出口 IP 仍由
   Cloudflare 决定，首页会显示实际出口 IP 和国家。
3. 账号页点「注册新账号」，或粘贴 config.json 导入。WARP+ 在账号行填 License Key。
4. 通用页选出口地区、节点 IP 偏好、拥塞控制，启用服务。
5. 首页点「连接」，状态、出口 IP、延迟会显示出来。
6. 代理页开 TUN / SOCKS5（默认 1080）/ HTTP 代理（默认 8080）。
7. 路由页加直连、拦截、代理规则，广告拦截与按国家直连。
8. 链式代理页选 OpenVPN / WireGuard / Proton / VPN Gate / HTTP / SOCKS5。
   VPN Gate 可先点「获取节点列表」，再用 `usque-vpngate get <IP>` 取配置。
   注意：链式代理目前只在 WireGuard 模式下走外部链路，MASQUE 模式
   暂未接引擎内置的链式出口。
9. 节点订阅页填 HTTPS 明文订阅地址，点「更新订阅并测速」。
10. 场景页把账号、链式代理、节点、出口存成场景，一键应用。
11. 诊断页做快速检查或深度检查（60 秒趋势）。

## 页面对照（原项目 → 本插件）

| 原项目页面 | 本插件页面 |
| --- | --- |
| 首页（连接、出口） | 首页 |
| 代理（TUN/SOCKS5/HTTP） | 代理 |
| 场景 Profiles | 场景 |
| 链式代理 | 链式代理 |
| 出口地区 | 通用 → 出口地区 |
| 网络质量 | 诊断 |
| 诊断 | 诊断 |
| 绕过设置（直连/拦截/广告/按国家） | 路由与分流 |
| 加密 DNS（DoH/DoT） | 路由与分流 → 加密 DNS |
| 账号管理 | 账号 |
| 设置、高级设置 | 设置、通用 → 传输 |

## 重要说明（实话）

- **MASQUE 引擎已包含**：默认隧道就是原版 MASQUE 引擎（QUIC / HTTP-3）。
  WireGuard 模式保留为备用，通用页可切换。包约 35MB（引擎静态二进制
  33.5MB + 依赖 20MB）。引擎二进制已验证可运行（`--validate-only`、
  守护进程 ping/status 正常），但完整 MASQUE 连接（注册 + 隧道）只能
  在路由器上验证，本机出口直连 UDP 443 被挡，测不了。
- **出口 IP 选择的含义**：通用页手动填的是 MASQUE 会话连接的 Cloudflare
  边缘 IP（默认 162.159.198.2 / 2606:4700:103::2，端口 443，
  SNI speed.cloudflare.com）；WARP 分配给你的出口 IP 仍由 Cloudflare
  决定，首页显示的是实际出口 IP 和国家。预设地区（us/de/fi/nl/gb/my）
  是 IPv6-only 的精选地区，走 `<地区>.v6.<套餐>.orangesky.dev`。
- **出口地区是偏好**：通用页的地区选项（US/JP/SG……）对应原版的
  ExitRegion 机制，在 MASQUE 模式下由引擎的 region helper 实现；
  不能保证每次都落在所选国家。
- **链式代理**：只在 WireGuard 模式下走外部链路；MASQUE 模式暂未接
  引擎内置的链式出口（vpn_chain），这是目前最大的剩余缺口。
- **文件 vault**：路由器没有 Secret Service，WARP 私钥等存在
  `/etc/usque/vault`（0700 目录、0600 文件），保护强度与
  `/etc/config/usque` 里的 WireGuard 私钥同级。
- **root 引擎**：上游 agent 拒绝 root 引擎；本插件的 agent 反过来要求
  root + 可执行文件 SHA-256 与安装记录一致，因为路由器只有 root。
- **不改系统 DNS**：agent 不碰 dnsmasq；隧道 DNS 由引擎数据平面内部处理。
- **无桌面 kill-switch**：不装原版的 nftables kill-switch；LAN 流量的
  执行层是插件已有的 fwmark 规则。
- **按应用分流**：桌面版的 per-app 规则在路由器上没有对应物，未实现。
- **域名规则**：直连/拦截/代理域名在应用时解析成 IP 写入 nftables/ipset
  集合，TTL 过期后需重启服务重新解析。
- **广告拦截**：内置一小份常见广告域名表，不是原项目的完整规则。
- **按国家直连**：从 ipdeny 拉取国家 IP 段，需要路由器能访问外网。
- **HTTP/SOCKS5 链式出口**：需装 sing-box，走 TPROXY，属实验性功能。
- **首次注册需要联网**：MASQUE 模式首次启动要向 Cloudflare 注册
  WARP 身份，路由器必须能直连 Cloudflare 注册接口；注册失败时服务起不来，
  可看 `/var/log/usque-router.log`，或跑 `usque-control masque-register` 手动重试。
- 凭据（私钥、token、License Key）只存在本机 `/etc/config/usque`、
  `/etc/usque/vault`，不要外传。

## 从源码构建

编 MASQUE 引擎二进制要另外装 Rust 工具链（rustup + musl target）与
zig（做 C/C++ 交叉编译），并用 `RUSTFLAGS="-C link-self-contained=no"`
（否则 zig 的 CRT 与 Rust 自带的 CRT 重复定义 `_start`，链接失败）。
完整步骤见 `router/PLAN-A-NOTES.md`，大体是：

```sh
# 1. 在上游 usque-app 源码里打 musl 类型补丁（只改类型、不改行为）
git apply router/usque-ipc-musl.patch
# 2. 编上游引擎与 agent（x86_64-unknown-linux-musl）
export CC=zig-cc CXX=zig-cxx
CARGO_BUILD_JOBS=2 RUSTFLAGS="-C link-self-contained=no" \
  cargo build --locked --release -p usque-engine -p usque-agent \
  --target x86_64-unknown-linux-musl
# 3. 编本仓库 router/ 的两个二进制
cd router
CARGO_BUILD_JOBS=2 RUSTFLAGS="-C link-self-contained=no" \
  cargo build --release --target x86_64-unknown-linux-musl
```

编好后把两个二进制放进包内对应位置（引擎宿主 →
`root/usr/lib/usque/usque-engine`，agent →
`root/usr/bin/usque-router-agent`），并按引擎 SHA-256 生成
`root/etc/usque/install.json`（schema_version 1、version 0.4.1、
protocol_version 3、format ipk、architecture amd64）。

打包用仓库根目录的 `./build-ipk.sh`：把 LuCI 文件（`luasrc/`）与系统文件
（`root/`）按 OpenWrt ipk 结构组装（control、data、conffiles、postinst），
依赖包用 `resolve-deps.py` 按 `bundles-list.tsv` 从 24.10.8 官方源重新下载。

也可以把整个目录放进 OpenWrt feeds/luci/applications，用自带 Makefile
编译（不含 MASQUE 引擎二进制，需另行编译放入）。

## 许可证

本插件代码 MIT。原项目 usque-app 同样为 MIT 协议，与 Cloudflare, Inc.
无关联，未获其赞助或认可。
