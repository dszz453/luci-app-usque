# Plan A — MASQUE 引擎接入说明（2026-12-28，引擎已编出并打包）

## 已完成（代码层面，全部在 `~/workspace/luci-app-usque` 内）

- `router/`：原创 Rust crate（MIT，`usque-router` v0.4.1）：
  - `src/main.rs` — 引擎宿主守护进程 `usque-router`：把上游
    `usque-engine` 当库链接，注入文件 vault（`src/vault.rs`，
    `/etc/usque/vault`，0700 目录 / 0600 文件），进程内调用
    `ControlService::handle` 做注册 / 连接 / 断开 / 状态，并提供
    JSON-lines Unix socket（默认 `/run/usque/router.sock`）给
    `usque-control`。命令：`ping` / `status` / `connect` /
    `disconnect` / `register` / `shutdown`。`--validate-only`
    会创建默认引擎配置文件（供 `usque-control` 打补丁用）。
  - `src/bin/usque-router-agent.rs` — 最小 OpenWrt agent：
    说上游 agent 协议（protocol version 3），负责 TUN 创建、
    table 100 策略路由、fwmark 0x1 规则、MASQUE 直连出口租约
    （`SO_BINDTODEVICE` 到 WAN 口）；不改系统 DNS、不装桌面版
    nftables kill-switch。认证：对端 uid 必须为 0，且可执行文件
    路径与 SHA-256 必须与 `/etc/usque/install.json` 一致
    （与上游“拒绝 root 引擎”相反，路由器只有 root，属已记录偏差）。
  - `Cargo.toml` — 含与上游工作区相同的 `[patch.crates-io]`
    表（见下节“路由器 crate 的补丁表”）。
  - `Cargo.lock` — 生成的锁定文件（vendored 补丁源已锁定为路径依赖）。
- `luasrc/model/cbi/usque/general.lua`：通用页新增隧道模式
  （MASQUE / WireGuard）与 MASQUE 出口 IP 选择（自动 / 手动、
  IPv4 / IPv6 / 端口 / SNI、预设地区 us/de/fi/nl/gb/my）。
- `root/etc/config/usque`：`global.tunnel_mode`（默认 `masque`），
  `exit.endpoint_selection` / `endpoint_ipv4`（默认 162.159.198.2）/
  `endpoint_ipv6`（默认 2606:4700:103::2）/ `endpoint_port`（443）/
  `endpoint_sni`（speed.cloudflare.com）/ `endpoint_preset_region`（空）。
- `root/usr/bin/usque-control`：MASQUE 启停（先起 agent 再起引擎
  宿主 → 等 control socket → 首次自动注册 → connect）、
  `sync_engine_config`（用 jq 把 UCI 的出口设置打进引擎配置的
  `.network.endpoint`，即引擎 hydrate runtime profile 的来源；
  必须在守护进程启动前打）、`masque-register` /
  `masque-status` 命令、`status-json` 增加 `tunnel_mode` /
  `masque_phase` / `masque_error`。WireGuard 路径原样保留为备用。
- `root/usr/lib/usque/usque-engine`：引擎宿主二进制（静态 musl，
  33,547,352 字节），SHA-256
  `7c691090f4560caf1825e6de53cd51c34c1326195e8c51f21d94fd26c9230dba`。
- `root/usr/bin/usque-router-agent`：agent 二进制（静态 musl，
  1,178,192 字节），SHA-256
  `02cab1fe664161ff15e9a6ff86af8651681df8c8feff8de1eee96ca18ed0abaa`。
- `root/etc/usque/install.json`：安装记录（schema_version 1、
  version 0.4.1、protocol_version 3、format ipk、architecture
  amd64、engine_sha256 为上面引擎的 SHA-256）。
- `README.md`：已更新为 A 方案说明、出口 IP 选择语义、已记录偏差与局限。
- 工具链：Rust 1.97.1（rustup，`~/.cargo/bin`）、musl target 已装、
  zig 0.15.1（`~/workspace/toolchains/`）做 C/C++ 交叉编译
  （wrapper `zig-cc` / `zig-cxx` 过滤 cc-rs 传入的
  `--target=x86_64-unknown-linux-musl`），`~/.cargo/config.toml`
  指定 musl 目标的 linker 为 `zig-cc`。

## 上游 musl 补丁（用户 2026-12-28 12:43 明确授权）

上游代码只按 glibc 桌面目标写，musl 下有三处类型不匹配，全部是
类型转换、不改行为。补丁全文在 `router/usque-ipc-musl.patch`
（`git diff`，3 个文件，59 行插入、34 行删除）：

1. `crates/usque-ipc/src/unix_fd.rs` — `msghdr.msg_controllen` 与
   `cmsghdr.cmsg_len` 在 glibc 是 `size_t`（usize），musl 是
   `socklen_t`（u32）：赋值处改成 `as _`（按字段实际类型推断），
   读 `cmsg_len` 处先 `as usize` 再算术；另 `libc::CMSG_LEN` 在
   musl 返回 u32，也要 `as usize`。
2. `crates/usque-transport/src/udp_io/unix_batch.rs` — musl 的
   `sendmmsg`/`recvmmsg` flags 参数是 `c_uint`，glibc 是 `c_int`：
   三处 `MSG_DONTWAIT` / `MSG_TRUNC` 传参改成 `as _`；musl 的
   `msghdr` 在 64 位下有私有 `__pad1`/`__pad2` 填充字段，结构体
   字面量和 `..base` 语法都不能用，改成 `mem::zeroed()` 后逐字段赋值。
3. `crates/usque-agent/src/linux/network.rs` — musl 的 `ioctl`
   request 参数是 `c_int`，glibc 是 `c_ulong`：两处魔数改用
   libc 自带的 `TUNGETIFF` / `TUNSETIFF` 常量（`Ioctl` 类型，
   数值与原来魔数相同；上游引擎同文件已这样用）。

## 链接修复：`RUSTFLAGS="-C link-self-contained=no"`

Rust 给 musl 目标默认带自带的 `rcrt1.o`（`_start`），zig-cc 也会
注入自己的 musl `crt1.o`，两者重复定义 `_start` / `_start_c`，
链接失败。关掉 Rust 的自带 CRT（`link-self-contained=no`），让
zig 提供 CRT 后链接通过，产物仍是静态 musl 二进制。

## 路由器 crate 的补丁表（`router/Cargo.toml`）

`[patch.crates-io]` 只在工作区根目录生效。`router/` 是独立工作区，
不加这张表 cargo 会从 crates.io 下真正的 `boring-sys` /
`ts_netstack_smoltcp` / `quiche` 等，缺上游 fork 的 API
（`USQUE_SSL_CTX_*`、`TcpBufferMetrics` 等），`usque-transport`
编不过。已把上游工作区的 5 条补丁原样抄到 `router/Cargo.toml`
（路径改为 `../../usque-app-ref/third_party/...`），并重新生成
`router/Cargo.lock`（补丁源锁定为路径依赖）。

## 路由器 crate 的 API 适配（上一轮代码与上游实际 API 的出入）

- `AgentState.plan` 是 `Option<Box<TunnelPlan>>`：`state.plan.clone().map(Box::new)`。
- `PlatformState`（agent.proto）有 19 个字段，上一轮只填了 8 个：
  补了 `expected/actual_dns_state`、`expected/actual_wfp_state`
 （空串，路由器不管 DNS/WFP）、`system_proxy_lease: false`、
  `recovery_journal_state`（空串）、`pending_cleanup: false`、
  `journal_generation`（取 agent 自身 generation）、
  `automatic_recovery` / `recovery_diagnostics` / `device`（None）。
- `ProvisionIdentityRequest.use_p384`（proto 新增字段）：填 `false`
  （P-256，上游默认）。

## 构建方法（复现）

```sh
export PATH="$HOME/.cargo/bin:$PATH"
export CC="$HOME/workspace/toolchains/zig-cc" CXX="$HOME/workspace/toolchains/zig-cxx"
# 1. 上游引擎 + agent（验证用，-p usque-agent 不进包）
cd ~/workspace/usque-app-ref
CARGO_BUILD_JOBS=2 RUSTFLAGS="-C link-self-contained=no" \
  cargo build --locked --release -p usque-engine -p usque-agent \
  --target x86_64-unknown-linux-musl
# 2. 路由器两个二进制
cd ~/workspace/luci-app-usque/router
CARGO_BUILD_JOBS=2 RUSTFLAGS="-C link-self-contained=no" \
  cargo build --release --target x86_64-unknown-linux-musl
# 3. 打包（用户已授权运行 build-ipk.sh）
cd ~/workspace/luci-app-usque
cp router/target/x86_64-unknown-linux-musl/release/usque-router \
   root/usr/lib/usque/usque-engine
cp router/target/x86_64-unknown-linux-musl/release/usque-router-agent \
   root/usr/bin/usque-router-agent
chmod 755 root/usr/lib/usque/usque-engine root/usr/bin/usque-router-agent
# install.json 按引擎 SHA-256 生成（见上节），然后：
./build-ipk.sh
```

## 验证结果（2026-12-28）

- 上游构建：`cargo build --locked --release -p usque-engine -p usque-agent
  --target x86_64-unknown-linux-musl`，BUILD EXIT=0
  （`libusque_engine.rlib` 33,147,014 字节；`usque-agent` 可执行，
  `--help` / `--version` 正常）。
- 路由器构建：BUILD EXIT=0；`usque-router` 33,547,352 字节、
  `usque-router-agent` 1,178,192 字节，均为静态 musl x86-64 ELF，
  `--help` / `--version` 均正常（均为 0.4.1）。
- `usque-router --config /tmp/test-engine.json --validate-only`：
  exit 0，"engine configuration is valid"，生成默认配置（0600，
  含 `.network.endpoint`，与 `sync_engine_config` 的补丁目标一致）。
- 引擎守护进程实测：起 `--config` + `--control-sock` 后，
  `{"cmd":"ping"}` 回 `{"ok":true}`；
  `{"cmd":"status"}` 回 `{"ok":true,"phase":1,"phase_name":"disconnected",...}`；
  SIGTERM 干净退出。
- agent 实测：带正确 install.json 可启动并在 socket 上监听；
  引擎二进制路径不存在时启动即报错；TUN 是按需创建（只在引擎
  请求隧道时建，启动时不建）。
- `sh -n`：8 个 shell 脚本全部通过（含 usque-control、
  usque-install-bundle、build-ipk.sh）。
- `luac -p`：9 个 Lua 文件全部通过（本 VM 之前无 luac，现装了
  lua5.4 做的检查）。
- `cargo fmt --check`（router）：通过。
- ipk：`luci-app-usque_0.4.1-1_all.ipk`，36,348,634 字节（约 35MB，
  引擎 33.5MB + 依赖 20MB，gzip 压缩后）。内容核查：含
  `/usr/lib/usque/usque-engine`、`/usr/bin/usque-router-agent`、
  `/etc/usque/install.json`、59 个 24.10.8 依赖包、全部 LuCI 页面与
  脚本；control 文件 `Depends: libc`；从包内解出的引擎 SHA-256 与
  install.json 记录一致（7c691090…）。

## 剩余缺口（即使引擎编过之后）

- 链式代理未接引擎内置的 vpn_chain：MASQUE 模式下链式代理页
  的外部链路不生效（WireGuard 模式可用）。
- 完整 MASQUE 连接只能在用户路由器上验证：本 VM 出口是 HTTP
  CONNECT 代理，直连 UDP 443 与引擎注册 HTTPS 直连很可能被挡；
  本次只验证到守护进程 ping/status，connect/register 未跑。
- `usque-control` 的 MASQUE 分支依赖路由器上的 `nc -U`
  （busybox nc 的 Unix socket 支持）与 `pgrep`/`pkill`，
  需在路由器上核实可用。
- 首次注册需要路由器能直连 Cloudflare 注册接口。
- `usque-router` 的 `shutdown` 命令目前直接退出进程，未走
  优雅的 `service.shutdown()`；agent 的掉线恢复会清理隧道，
  但属于待改进点。
- MASQUE 模式需要 `/dev/net/tun`（kmod-tun，依赖包里已有，
  内核 6.6.144，见 README 的依赖说明）。
