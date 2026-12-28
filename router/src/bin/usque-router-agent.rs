//! usque-router-agent: minimal OpenWrt agent for the upstream Usque engine.
//!
//! The stock `usque-agent` is a desktop daemon: it requires systemd-resolved
//! or NetworkManager over D-Bus, `busctl`, and a desktop install record, and
//! it refuses to serve a root engine. None of that exists on OpenWrt.
//!
//! This agent speaks the same upstream agent protocol (proto3, 4-byte
//! big-endian length-prefixed frames, optional TUN fd via SCM_RIGHTS, peer
//! authenticated by the install record's engine SHA-256) but implements the
//! host side the router way:
//!   - TUN via /dev/net/tun, addresses + MTU from the engine's TunnelPlan.
//!   - Policy routing in a dedicated table (default via TUN, `throw` routes
//!     for split exclusions, WAN routes for the MASQUE endpoints and DNS
//!     servers), selected by the same fwmark the plugin's nftables rules use.
//!   - MASQUE egress leases: the engine's UDP/TCP sockets are pinned to the
//!     WAN interface with SO_BINDTODEVICE so they never enter the tunnel.
//!   - System DNS is NOT touched: the router's dnsmasq keeps serving LAN
//!     clients; tunnel DNS is handled inside the engine's data plane.
//!   - No nftables kill-switch guard is installed (the plugin's own fwmark
//!     rules in usque-control remain the enforcement).
//!
//! Authentication (documented deviation): the upstream agent requires the
//! engine to run as a *non-root* user; on a router root is the only user,
//! so this agent instead requires the peer to be root AND its executable's
//! SHA-256 to match the install record. The install record itself lives at
//! the upstream path /etc/usque/install.json.

use std::{
    collections::HashMap,
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

use clap::Parser;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use usque_ipc::{
    agent_v1::{
        self, AgentCapabilities, AgentError, AgentRequest, AgentResponse, AgentState,
        DirectEgressLease, EndpointProbeLease, LinuxTunSession, PhysicalInterface,
        PhysicalNetworkInfo, PlatformState, agent_request, agent_response,
    },
    decode_frame, encode_frame_vec,
    unix_fd::{self, PeerCredentials},
};

const AGENT_PROTOCOL_VERSION: u32 = 3;
const SOCKET_PATH: &str = "/run/usque/agent.sock";
const INSTALL_RECORD_PATH: &str = "/etc/usque/install.json";
const ROUTE_TABLE_DEFAULT: u32 = 100;
const FWMARK_DEFAULT: u32 = 0x1;

/// Upstream install record format (see usque-agent/src/linux/auth.rs).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct InstallRecord {
    schema_version: u32,
    version: String,
    protocol_version: u32,
    format: String,
    architecture: String,
    engine_sha256: String,
}

impl InstallRecord {
    fn validate(&self) -> Result<(), String> {
        if self.schema_version != 1
            || self.protocol_version != AGENT_PROTOCOL_VERSION
            || self.version != env!("CARGO_PKG_VERSION")
            || self.architecture != "amd64"
            || !matches!(self.format.as_str(), "deb" | "rpm" | "appimage" | "ipk")
            || self.engine_sha256.len() != 64
            || !self
                .engine_sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err("incompatible or malformed installation record".to_string());
        }
        Ok(())
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "usque-router-agent",
    version,
    about = "Minimal OpenWrt agent for the Usque MASQUE engine"
)]
struct Args {
    /// Agent Unix socket (upstream path).
    #[arg(long, default_value = SOCKET_PATH)]
    socket: PathBuf,
    /// Install record with the engine SHA-256 (upstream path).
    #[arg(long, default_value = INSTALL_RECORD_PATH)]
    install_record: PathBuf,
    /// TUN interface name to create.
    #[arg(long, default_value = "usque")]
    tun_name: String,
    /// Routing table id for tunnel policy routes.
    #[arg(long, default_value_t = ROUTE_TABLE_DEFAULT)]
    route_table: u32,
    /// fwmark selecting the tunnel table.
    #[arg(long, default_value_t = FWMARK_DEFAULT)]
    fwmark: u32,
    /// WAN interface for MASQUE egress (auto-detected from the default route).
    #[arg(long)]
    wan_if: Option<String>,
    /// Engine binary path authenticated against the install record.
    #[arg(long, default_value = "/usr/lib/usque/usque-engine")]
    engine_path: PathBuf,
}

fn log(msg: &str) {
    eprintln!("[usque-router-agent] {msg}");
}

fn agent_error(code: &str, message: impl Into<String>, retryable: bool) -> AgentError {
    AgentError {
        code: code.to_string(),
        message: message.into(),
        retryable,
        linux_detail: None,
    }
}

// ---------------------------------------------------------------------------
// Small host helpers (ip command, interfaces, DNS, hashing)
// ---------------------------------------------------------------------------

fn ip_bin() -> &'static str {
    for candidate in ["/usr/sbin/ip", "/sbin/ip", "/usr/bin/ip"] {
        if Path::new(candidate).exists() {
            return candidate;
        }
    }
    "ip"
}

fn run_ip(args: &[&str]) -> Result<(), String> {
    let status = Command::new(ip_bin())
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("failed to run ip: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("ip {} failed: {}", args.join(" "), status))
    }
}

fn run_ip_output(args: &[&str]) -> Result<String, String> {
    let output = Command::new(ip_bin())
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("failed to run ip: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(format!("ip {} failed", args.join(" ")))
    }
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Interface index + name of the default-route interface, from /proc/net/route.
fn default_route_iface() -> Option<(u32, String)> {
    let content = std::fs::read_to_string("/proc/net/route").ok()?;
    for line in content.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() > 2 && fields[1] == "00000000" {
            let name = fields[0].to_string();
            let index = unsafe { libc::if_nametoindex(name.as_ptr() as *const libc::c_char) };
            if index != 0 {
                return Some((index, name));
            }
        }
    }
    None
}

fn resolv_dns_servers() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(content) = std::fs::read_to_string("/etc/resolv.conf") {
        for line in content.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("nameserver") {
                let ip = rest.trim();
                if !ip.is_empty() {
                    out.push(ip.to_string());
                }
            }
        }
    }
    out
}

struct IfInfo {
    index: u32,
    name: String,
    has_ipv4: bool,
    has_ipv6: bool,
}

/// Enumerate interfaces with getifaddrs (no external tools).
fn list_interfaces() -> Vec<IfInfo> {
    let mut out: Vec<IfInfo> = Vec::new();
    unsafe {
        let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut head) != 0 || head.is_null() {
            return out;
        }
        let mut cur = head;
        while !cur.is_null() {
            let ifa = &*cur;
            if !ifa.ifa_addr.is_null() && !ifa.ifa_name.is_null() {
                let name = std::ffi::CStr::from_ptr(ifa.ifa_name)
                    .to_string_lossy()
                    .into_owned();
                let family = (*ifa.ifa_addr).sa_family as i32;
                let index = libc::if_nametoindex(ifa.ifa_name);
                if index != 0 {
                    let entry = out.iter_mut().find(|e: &&mut IfInfo| e.index == index);
                    match entry {
                        Some(e) => {
                            if family == libc::AF_INET {
                                e.has_ipv4 = true;
                            } else if family == libc::AF_INET6 {
                                e.has_ipv6 = true;
                            }
                        }
                        None => out.push(IfInfo {
                            index,
                            name,
                            has_ipv4: family == libc::AF_INET,
                            has_ipv6: family == libc::AF_INET6,
                        }),
                    }
                }
            }
            cur = (*cur).ifa_next;
        }
        libc::freeifaddrs(head);
    }
    out
}

// ---------------------------------------------------------------------------
// TUN device
// ---------------------------------------------------------------------------

struct TunDevice {
    fd: OwnedFd,
    name: String,
    index: u32,
}

fn create_tun(name: &str) -> Result<TunDevice, String> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open("/dev/net/tun")
        .map_err(|e| format!("open /dev/net/tun: {e}"))?;
    let fd = OwnedFd::from(file);
    // SAFETY: zeroed ifreq, TUNSETIFF with a bounded name.
    let mut req: libc::ifreq = unsafe { std::mem::zeroed() };
    let name_bytes = name.as_bytes();
    if name_bytes.len() >= 16 {
        return Err("tun name too long".to_string());
    }
    unsafe {
        std::ptr::copy_nonoverlapping(
            name_bytes.as_ptr(),
            req.ifr_name.as_mut_ptr() as *mut u8,
            name_bytes.len(),
        );
        req.ifr_ifru.ifru_flags = (libc::IFF_TUN | libc::IFF_NO_PI) as i16;
        if libc::ioctl(fd.as_raw_fd(), libc::TUNSETIFF, &req) != 0 {
            return Err(format!("TUNSETIFF: {}", std::io::Error::last_os_error()));
        }
        // Re-read the actual name the kernel assigned.
        let mut actual = [0u8; 16];
        std::ptr::copy_nonoverlapping(req.ifr_name.as_ptr() as *const u8, actual.as_mut_ptr(), 16);
        let end = actual.iter().position(|b| *b == 0).unwrap_or(16);
        let actual_name = String::from_utf8_lossy(&actual[..end]).into_owned();
        let index = libc::if_nametoindex(actual_name.as_ptr() as *const libc::c_char);
        if index == 0 {
            return Err("created TUN has no index".to_string());
        }
        Ok(TunDevice {
            fd,
            name: actual_name,
            index,
        })
    }
}

fn dup_tun(fd: &OwnedFd) -> Result<OwnedFd, String> {
    let raw = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
    if raw < 0 {
        return Err(format!("dup TUN fd: {}", std::io::Error::last_os_error()));
    }
    // SAFETY: fcntl returned a fresh owned fd.
    Ok(unsafe { OwnedFd::from_raw_fd(raw) })
}

// ---------------------------------------------------------------------------
// Agent state machine
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Clean = 1,
    Preparing = 2,
    Prepared = 3,
    Active = 4,
    Recovering = 6,
    RecoveryRequired = 7,
}

struct Lease {
    remote: String,
    protocol: u32,
    interface_index: u32,
}

struct State {
    phase: Phase,
    operation_id: String,
    profile_id: String,
    plan: Option<agent_v1::TunnelPlan>,
    tun: Option<TunDevice>,
    addresses_applied: bool,
    /// Exact `ip` argument lists to remove on rollback (in reverse order).
    routes_added: Vec<Vec<String>>,
    rule_added: bool,
    generation: u64,
    next_lease_id: u64,
    leases: HashMap<u64, Lease>,
    probe_leases: HashMap<u64, u64>,
    packet_session_open: bool,
    wan: Option<(u32, String)>,
    wan_gateway: Option<String>,
    endpoint_candidates: Vec<String>,
    last_iface_signature: String,
}

impl State {
    fn new(wan: Option<(u32, String)>, wan_gateway: Option<String>) -> Self {
        Self {
            phase: Phase::Clean,
            operation_id: String::new(),
            profile_id: String::new(),
            plan: None,
            tun: None,
            addresses_applied: false,
            routes_added: Vec::new(),
            rule_added: false,
            generation: 1,
            next_lease_id: 1,
            leases: HashMap::new(),
            probe_leases: HashMap::new(),
            packet_session_open: false,
            wan,
            wan_gateway,
            endpoint_candidates: Vec::new(),
            last_iface_signature: String::new(),
        }
    }
}

struct Agent {
    tun_name: String,
    route_table: u32,
    fwmark: u32,
    engine_path: PathBuf,
    record: InstallRecord,
    state: Mutex<State>,
}

type HandlerResult = Result<(agent_response::Payload, Option<OwnedFd>), AgentError>;

fn err(code: &str, message: String) -> AgentError {
    agent_error(code, message, false)
}

impl Agent {
    fn state_response(&self) -> AgentState {
        let state = self.state.lock().unwrap();
        AgentState {
            phase: state.phase as i32,
            operation_id: state.operation_id.clone(),
            profile_id: state.profile_id.clone(),
            kill_switch_active: false,
            system_proxy_active: false,
            packet_session_active: state.packet_session_open,
            journal_generation: state.generation,
            warnings: vec![],
            automatic_recovery: None,
            plan: state.plan.clone().map(Box::new),
            device: None,
            replacement: None,
            linux_platform: Some(agent_v1::LinuxPlatformState {
                routes_known: state.phase == Phase::Active,
                routes_consistent: state.phase == Phase::Active,
                dns_known: true,
                dns_consistent: true,
                tun_known: state.tun.is_some(),
                tun_present: state.tun.is_some(),
            }),
        }
    }

    fn capabilities(&self) -> AgentCapabilities {
        AgentCapabilities {
            wintun: false,
            wfp_kill_switch: false,
            interface_addresses: true,
            interface_dns: false,
            system_proxy: false,
            shared_packet_ring: false,
            operating_system: "linux".to_string(),
            architecture: "x86_64".to_string(),
            protocol_version: AGENT_PROTOCOL_VERSION,
            dynamic_direct_egress: true,
            physical_dns_snapshot: true,
            exact_generation_egress: true,
            guarded_recovery: false,
            automatic_recovery: false,
            deferred_network_configuration: true,
            reusable_tun_device: false,
            automatic_endpoint_leases: true,
            protected_tunnel_replacement: false,
            endpoint_preset_leases: true,
            linux_tun: true,
            nftables_kill_switch: false,
            unix_fd_transfer: true,
            dynamic_hostname_endpoint_leases: true,
            connected_endpoint_probe_leases: true,
            windows_application_ingress: false,
            windows_lan_blocks: false,
        }
    }

    fn physical_network_info(&self) -> PhysicalNetworkInfo {
        let ifaces = list_interfaces();
        let dns = resolv_dns_servers();
        let signature = ifaces
            .iter()
            .map(|i| {
                format!(
                    "{}:{}{}",
                    i.index,
                    i.name,
                    i.has_ipv4 as u8 + (i.has_ipv6 as u8) * 2
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let mut state = self.state.lock().unwrap();
        if state.last_iface_signature != signature {
            if !state.last_iface_signature.is_empty() {
                state.generation += 1;
            }
            state.last_iface_signature = signature;
        }
        let generation = state.generation;
        let wan_index = state.wan.as_ref().map(|(i, _)| *i);
        drop(state);
        let interfaces = ifaces
            .into_iter()
            .map(|i| {
                let mask = (i.has_ipv4 as u32) | ((i.has_ipv6 as u32) << 1);
                PhysicalInterface {
                    interface_luid: 0,
                    interface_index: i.index,
                    dns_servers: if Some(i.index) == wan_index {
                        dns.clone()
                    } else {
                        vec![]
                    },
                    address_family_mask: mask,
                }
            })
            .collect();
        PhysicalNetworkInfo {
            interfaces,
            generation,
        }
    }

    fn apply_addresses(&self, plan: &agent_v1::TunnelPlan, tun_name: &str) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        if state.addresses_applied {
            return Ok(());
        }
        let mut addrs: Vec<(String, u32)> = Vec::new();
        if !plan.assigned_ipv4.is_empty() {
            addrs.push((plan.assigned_ipv4.clone(), 32));
        }
        if !plan.assigned_ipv6.is_empty() {
            addrs.push((plan.assigned_ipv6.clone(), 128));
        }
        for (addr, prefix) in &addrs {
            run_ip(&[
                "addr",
                "replace",
                &format!("{addr}/{prefix}"),
                "dev",
                tun_name,
            ])?;
        }
        if plan.mtu > 0 {
            run_ip(&["link", "set", "dev", tun_name, "mtu", &plan.mtu.to_string()])?;
        }
        run_ip(&["link", "set", "dev", tun_name, "up"])?;
        state.addresses_applied = true;
        Ok(())
    }

    fn prepare(&self, req: agent_v1::PrepareTunnelRequest) -> HandlerResult {
        let plan = match req.plan {
            Some(p) => p,
            None => return Err(err("bad_plan", "prepare without a tunnel plan".to_string())),
        };
        let mut state = self.state.lock().unwrap();
        if state.phase != Phase::Clean {
            if state.operation_id == req.operation_id && state.phase == Phase::Prepared {
                return Ok((agent_response::Payload::Empty(agent_v1::Empty {}), None));
            }
            return Err(err(
                "busy",
                format!("agent is in phase {:?}, cannot prepare", state.phase),
            ));
        }
        state.phase = Phase::Preparing;
        state.operation_id = req.operation_id.clone();
        state.profile_id = plan.profile_id.clone();
        state.plan = Some(plan.clone());
        state.endpoint_candidates = plan.endpoint_candidates.clone();
        drop(state);

        // Remove a stale interface from a previous crashed run.
        let _ = run_ip(&["link", "del", "dev", &self.tun_name]);
        let tun = create_tun(&self.tun_name).map_err(|e| err("tun_create", e))?;
        let tun_name = tun.name.clone();
        {
            let mut state = self.state.lock().unwrap();
            state.tun = Some(tun);
        }
        if !plan.defer_network_configuration {
            self.apply_addresses(&plan, &tun_name)
                .map_err(|e| err("address_apply", e))?;
        }
        // Router DNS is intentionally untouched (see header docs).
        let mut state = self.state.lock().unwrap();
        state.phase = Phase::Prepared;
        log(&format!(
            "prepared operation {} on {} (defer={})",
            req.operation_id, tun_name, plan.defer_network_configuration
        ));
        Ok((agent_response::Payload::Empty(agent_v1::Empty {}), None))
    }

    fn finalize(&self, req: agent_v1::FinalizeTunnelRequest) -> HandlerResult {
        let plan = match req.plan {
            Some(p) => p,
            None => {
                return Err(err(
                    "bad_plan",
                    "finalize without a tunnel plan".to_string(),
                ));
            }
        };
        let (phase, operation_id, tun_name) = {
            let state = self.state.lock().unwrap();
            (
                state.phase,
                state.operation_id.clone(),
                state.tun.as_ref().map(|t| t.name.clone()),
            )
        };
        if phase != Phase::Prepared || operation_id != req.operation_id {
            return Err(err("not_prepared", "tunnel is not prepared".to_string()));
        }
        if let Some(name) = tun_name {
            self.apply_addresses(&plan, &name)
                .map_err(|e| err("address_apply", e))?;
        }
        {
            let mut state = self.state.lock().unwrap();
            state.plan = Some(plan);
        }
        Ok((agent_response::Payload::Empty(agent_v1::Empty {}), None))
    }

    fn commit(&self, req: agent_v1::CommitTunnelRequest) -> HandlerResult {
        let (phase, operation_id, plan, tun_name) = {
            let state = self.state.lock().unwrap();
            (
                state.phase,
                state.operation_id.clone(),
                state.plan.clone(),
                state.tun.as_ref().map(|t| t.name.clone()),
            )
        };
        if phase != Phase::Prepared || operation_id != req.operation_id {
            return Err(err("not_prepared", "tunnel is not prepared".to_string()));
        }
        let plan = match plan {
            Some(p) => p,
            None => return Err(err("bad_plan", "no tunnel plan".to_string())),
        };
        let tun_name = match tun_name {
            Some(n) => n,
            None => return Err(err("no_tun", "no TUN device".to_string())),
        };
        let table = self.route_table.to_string();
        let mut added: Vec<Vec<String>> = Vec::new();
        let mut install = |args: Vec<String>| -> Result<(), String> {
            let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
            run_ip(&refs)?;
            added.push(args);
            Ok(())
        };
        let result = (|| -> Result<(), String> {
            if !plan.assigned_ipv4.is_empty() {
                install(vec![
                    "-4".into(),
                    "route".into(),
                    "replace".into(),
                    "default".into(),
                    "dev".into(),
                    tun_name.clone(),
                    "table".into(),
                    table.clone(),
                ])?;
            }
            if !plan.assigned_ipv6.is_empty() {
                install(vec![
                    "-6".into(),
                    "route".into(),
                    "replace".into(),
                    "default".into(),
                    "dev".into(),
                    tun_name.clone(),
                    "table".into(),
                    table.clone(),
                ])?;
            }
            // Split exclusions become throw routes: they fall through to the
            // main table (direct), exactly like the upstream agent's design.
            for net in &plan.split_exclusions {
                let family = if net.contains(':') { "-6" } else { "-4" };
                install(vec![
                    family.into(),
                    "route".into(),
                    "replace".into(),
                    "throw".into(),
                    net.clone(),
                    "table".into(),
                    table.clone(),
                ])?;
            }
            // MASQUE endpoints and DNS servers go direct via WAN in this
            // table, so LAN traffic to them never enters the tunnel.
            let (wan_index, wan_name, wan_gw) = {
                let state = self.state.lock().unwrap();
                (
                    state.wan.as_ref().map(|(i, _)| *i),
                    state.wan.as_ref().map(|(_, n)| n.clone()),
                    state.wan_gateway.clone(),
                )
            };
            let _ = wan_index;
            if let (Some(gw), Some(wan)) = (wan_gw, wan_name) {
                let mut direct: Vec<String> = plan.dns_servers.clone();
                direct.extend(plan.endpoint_candidates.iter().cloned());
                direct.extend(plan.control_api_candidates.iter().cloned());
                for host in direct {
                    let family = if host.contains(':') { "-6" } else { "-4" };
                    let prefix = if host.contains(':') { "/128" } else { "/32" };
                    install(vec![
                        family.into(),
                        "route".into(),
                        "replace".into(),
                        format!("{host}{prefix}"),
                        "via".into(),
                        gw.clone(),
                        "dev".into(),
                        wan.clone(),
                        "table".into(),
                        table.clone(),
                    ])?;
                }
            }
            // Policy rule selecting the table (idempotent check first).
            let rules = run_ip_output(&["rule", "show"])?;
            let want = format!("lookup {}", self.route_table);
            if !rules
                .lines()
                .any(|l| l.contains(&want) && l.contains(&format!("fwmark 0x{:x}", self.fwmark)))
            {
                install(vec![
                    "rule".into(),
                    "add".into(),
                    "fwmark".into(),
                    format!("0x{:x}", self.fwmark),
                    "lookup".into(),
                    table.clone(),
                ])?;
                let mut state = self.state.lock().unwrap();
                state.rule_added = true;
            }
            Ok(())
        })();
        if let Err(e) = result {
            // Best-effort rollback of the routes added so far, keeping the
            // family flag (["-4"/"-6","route","replace",...] -> ["-4"/"-6","route","del",...]).
            for args in added.iter().rev() {
                let del: Vec<&str> = args
                    .iter()
                    .map(|s| if s == "replace" { "del" } else { s.as_str() })
                    .collect();
                let _ = run_ip(&del);
            }
            return Err(err("route_apply", e));
        }
        let mut state = self.state.lock().unwrap();
        state.routes_added = added;
        state.phase = Phase::Active;
        log(&format!("committed operation {}", req.operation_id));
        Ok((agent_response::Payload::Empty(agent_v1::Empty {}), None))
    }

    fn rollback(&self, req: agent_v1::RollbackTunnelRequest) -> HandlerResult {
        let (phase, operation_id) = {
            let state = self.state.lock().unwrap();
            (state.phase, state.operation_id.clone())
        };
        if phase == Phase::Clean {
            return Ok((agent_response::Payload::Empty(agent_v1::Empty {}), None));
        }
        if !req.operation_id.is_empty() && req.operation_id != operation_id {
            return Err(err(
                "wrong_operation",
                "rollback for unknown operation".to_string(),
            ));
        }
        self.teardown();
        log("rolled back tunnel");
        Ok((agent_response::Payload::Empty(agent_v1::Empty {}), None))
    }

    fn teardown(&self) {
        let mut state = self.state.lock().unwrap();
        if state.rule_added {
            let _ = run_ip(&[
                "rule",
                "del",
                "fwmark",
                &format!("0x{:x}", self.fwmark),
                "lookup",
                &self.route_table.to_string(),
            ]);
            state.rule_added = false;
        }
        for args in state.routes_added.iter().rev() {
            // args look like ["-4","route","replace",...]; turn into del.
            let mut del: Vec<&str> = Vec::new();
            let mut i = 0;
            while i < args.len() {
                if args[i] == "replace" {
                    del.push("del");
                } else {
                    del.push(args[i].as_str());
                }
                i += 1;
            }
            // Skip the family flag position: ["-4","route","del",...] is valid.
            let _ = run_ip(&del);
        }
        state.routes_added.clear();
        if let Some(tun) = state.tun.take() {
            let _ = run_ip(&["link", "del", "dev", &tun.name]);
        }
        state.addresses_applied = false;
        state.packet_session_open = false;
        state.plan = None;
        state.operation_id.clear();
        state.profile_id.clear();
        state.phase = Phase::Clean;
    }

    fn open_packet_session(&self, req: agent_v1::OpenPacketSessionRequest) -> HandlerResult {
        let (phase, operation_id, generation) = {
            let state = self.state.lock().unwrap();
            (state.phase, state.operation_id.clone(), state.generation)
        };
        if !matches!(phase, Phase::Prepared | Phase::Active) || operation_id != req.operation_id {
            return Err(err("not_prepared", "tunnel is not ready".to_string()));
        }
        let (fd, index) = {
            let state = self.state.lock().unwrap();
            let tun = match state.tun.as_ref() {
                Some(t) => t,
                None => return Err(err("no_tun", "no TUN device".to_string())),
            };
            let fd = dup_tun(&tun.fd).map_err(|e| err("tun_dup", e))?;
            (fd, tun.index)
        };
        {
            let mut state = self.state.lock().unwrap();
            state.packet_session_open = true;
        }
        Ok((
            agent_response::Payload::LinuxTunSession(LinuxTunSession {
                operation_id: req.operation_id,
                interface_index: index,
                journal_generation: generation,
            }),
            Some(fd),
        ))
    }

    fn acquire_direct_egress(
        &self,
        req: agent_v1::AcquireDirectEgressRequest,
        fd: Option<OwnedFd>,
    ) -> HandlerResult {
        let fd = match fd {
            Some(f) => f,
            None => {
                return Err(err(
                    "no_descriptor",
                    "direct egress requires the socket descriptor".to_string(),
                ));
            }
        };
        let (generation, wan) = {
            let state = self.state.lock().unwrap();
            (state.generation, state.wan.clone())
        };
        if req.expected_generation != 0 && req.expected_generation != generation {
            return Err(err(
                "stale_generation",
                "network generation mismatch".to_string(),
            ));
        }
        if req.protocol != 6 && req.protocol != 17 {
            return Err(err(
                "bad_protocol",
                "only TCP (6) and UDP (17) are supported".to_string(),
            ));
        }
        // Pin the engine's socket to the WAN interface so MASQUE / registration
        // traffic never enters the tunnel's policy table.
        if let Some((_, ref wan_name)) = wan {
            let cname = std::ffi::CString::new(wan_name.as_str())
                .map_err(|_| err("bad_wan", "bad WAN interface name".to_string()))?;
            let rc = unsafe {
                libc::setsockopt(
                    fd.as_raw_fd(),
                    libc::SOL_SOCKET,
                    libc::SO_BINDTODEVICE,
                    cname.as_ptr() as *const libc::c_void,
                    cname.as_bytes_with_nul().len() as libc::socklen_t,
                )
            };
            if rc != 0 {
                return Err(err(
                    "bind_device",
                    format!("SO_BINDTODEVICE {} failed", wan_name),
                ));
            }
        }
        let mut state = self.state.lock().unwrap();
        let lease_id = state.next_lease_id;
        state.next_lease_id += 1;
        state.leases.insert(
            lease_id,
            Lease {
                remote: req.remote_endpoint.clone(),
                protocol: req.protocol,
                interface_index: wan.as_ref().map(|(i, _)| *i).unwrap_or(0),
            },
        );
        Ok((
            agent_response::Payload::DirectEgressLease(DirectEgressLease {
                interface_luid: 0,
                interface_index: wan.as_ref().map(|(i, _)| *i).unwrap_or(0),
                remote_endpoint: req.remote_endpoint.clone(),
                protocol: req.protocol,
                network_generation: if req.expected_generation != 0 {
                    req.expected_generation
                } else {
                    generation
                },
                linux_lease_id: lease_id,
                tunnel_local_endpoint: String::new(),
            }),
            None,
        ))
    }
}

// ---------------------------------------------------------------------------
// Request dispatch
// ---------------------------------------------------------------------------

impl Agent {
    fn dispatch(
        &self,
        request: AgentRequest,
        fd: Option<OwnedFd>,
    ) -> (AgentResponse, Option<OwnedFd>) {
        let request_id = request.request_id.clone();
        if request.protocol_version != AGENT_PROTOCOL_VERSION {
            return (
                AgentResponse {
                    request_id,
                    error: Some(agent_error(
                        "protocol_version",
                        format!(
                            "unsupported agent protocol version {}",
                            request.protocol_version
                        ),
                        false,
                    )),
                    payload: None,
                },
                None,
            );
        }
        let payload = match request.payload {
            None => {
                return (
                    AgentResponse {
                        request_id,
                        error: Some(agent_error("bad_request", "missing payload", false)),
                        payload: None,
                    },
                    None,
                );
            }
            Some(p) => p,
        };
        let result: HandlerResult = match payload {
            agent_request::Payload::GetCapabilities(_) => Ok((
                agent_response::Payload::Capabilities(self.capabilities()),
                None,
            )),
            agent_request::Payload::GetState(_) => {
                Ok((agent_response::Payload::State(self.state_response()), None))
            }
            agent_request::Payload::GetPhysicalNetworkInfo(_) => Ok((
                agent_response::Payload::PhysicalNetworkInfo(self.physical_network_info()),
                None,
            )),
            agent_request::Payload::PrepareTunnel(req) => self.prepare(req),
            agent_request::Payload::FinalizeTunnel(req) => self.finalize(req),
            agent_request::Payload::CommitTunnel(req) => self.commit(req),
            agent_request::Payload::RollbackTunnel(req) => self.rollback(req),
            agent_request::Payload::OpenPacketSession(req) => self.open_packet_session(req),
            agent_request::Payload::ClosePacketSession(req) => {
                let mut state = self.state.lock().unwrap();
                if state.operation_id == req.operation_id {
                    state.packet_session_open = false;
                }
                Ok((agent_response::Payload::Empty(agent_v1::Empty {}), None))
            }
            agent_request::Payload::Recover(_) => {
                Ok((agent_response::Payload::State(self.state_response()), None))
            }
            agent_request::Payload::AcquireDirectEgress(req) => self.acquire_direct_egress(req, fd),
            agent_request::Payload::ReleaseLinuxDirectEgress(req) => {
                let mut state = self.state.lock().unwrap();
                state.leases.remove(&req.lease_id);
                Ok((agent_response::Payload::Empty(agent_v1::Empty {}), None))
            }
            agent_request::Payload::AcquireEndpointProbeLease(req) => {
                let generation = {
                    let state = self.state.lock().unwrap();
                    state.generation
                };
                if req.expected_generation != 0 && req.expected_generation != generation {
                    Err(err(
                        "stale_generation",
                        "network generation mismatch".to_string(),
                    ))
                } else {
                    let mut state = self.state.lock().unwrap();
                    let lease_id = state.next_lease_id;
                    state.next_lease_id += 1;
                    state.probe_leases.insert(lease_id, generation);
                    Ok((
                        agent_response::Payload::EndpointProbeLease(EndpointProbeLease {
                            lease_id,
                            network_generation: generation,
                            ttl_seconds: 300,
                        }),
                        None,
                    ))
                }
            }
            agent_request::Payload::ReleaseEndpointProbeLease(req) => {
                let mut state = self.state.lock().unwrap();
                state.probe_leases.remove(&req.lease_id);
                Ok((agent_response::Payload::Empty(agent_v1::Empty {}), None))
            }
            agent_request::Payload::SetPresetEndpointCandidates(req) => {
                let mut state = self.state.lock().unwrap();
                state.endpoint_candidates = req.ipv6_candidates.clone();
                Ok((agent_response::Payload::Empty(agent_v1::Empty {}), None))
            }
            agent_request::Payload::SetHostnameEndpointCandidates(req) => {
                let mut state = self.state.lock().unwrap();
                state.endpoint_candidates = req.candidates.clone();
                Ok((agent_response::Payload::Empty(agent_v1::Empty {}), None))
            }
            agent_request::Payload::InspectPlatformState(_) => {
                let (phase, packet_session_active, generation) = {
                    let state = self.state.lock().unwrap();
                    (state.phase, state.packet_session_open, state.generation)
                };
                Ok((
                    agent_response::Payload::PlatformState(PlatformState {
                        service_state: "running".to_string(),
                        agent_phase: phase as i32,
                        active_tunnel_lease: phase == Phase::Active,
                        packet_session_active,
                        wintun_adapter_state: String::new(),
                        expected_route_count: 0,
                        actual_route_count_known: false,
                        actual_route_count: 0,
                        // Router agent does not manage DNS or WFP (Windows);
                        // no system proxy lease, no recovery journal.
                        expected_dns_state: String::new(),
                        actual_dns_state: String::new(),
                        expected_wfp_state: String::new(),
                        actual_wfp_state: String::new(),
                        system_proxy_lease: false,
                        recovery_journal_state: String::new(),
                        pending_cleanup: false,
                        journal_generation: generation,
                        automatic_recovery: None,
                        recovery_diagnostics: None,
                        device: None,
                    }),
                    None,
                ))
            }
            // Not supported by this router agent (capabilities say so).
            agent_request::Payload::AcquireDeviceLease(_)
            | agent_request::Payload::ReleaseDeviceLease(_)
            | agent_request::Payload::ResumeTunnel(_)
            | agent_request::Payload::ReplaceTunnel(_)
            | agent_request::Payload::AbortReplacement(_)
            | agent_request::Payload::BeginChainTransition(_)
            | agent_request::Payload::RestartAutomaticRecovery(_)
            | agent_request::Payload::RecoverOrphaned(_)
            | agent_request::Payload::ApplySystemProxy(_)
            | agent_request::Payload::RestoreSystemProxy(_)
            | agent_request::Payload::AcquireTunnelLease(_)
            | agent_request::Payload::ApplicationIngress(_)
            | agent_request::Payload::ApplicationEgress(_)
            | agent_request::Payload::SetWindowsLanBlocks(_)
            | agent_request::Payload::Macos(_) => Err(err(
                "unsupported",
                "this agent operation is not supported on the router".to_string(),
            )),
        };
        match result {
            Ok((payload, out_fd)) => (
                AgentResponse {
                    request_id,
                    error: None,
                    payload: Some(payload),
                },
                out_fd,
            ),
            Err(error) => (
                AgentResponse {
                    request_id,
                    error: Some(error),
                    payload: None,
                },
                None,
            ),
        }
    }
}

// ---------------------------------------------------------------------------
// Authentication + server loop
// ---------------------------------------------------------------------------

fn authenticate_peer(
    socket: &UnixStream,
    record: &InstallRecord,
    engine_path: &Path,
) -> Result<PeerCredentials, String> {
    unix_fd::enable_credentials(socket).map_err(|e| e.to_string())?;
    let peer = unix_fd::peer_credentials(socket).map_err(|e| e.to_string())?;
    // Router deviation (documented): the engine host runs as root, the only
    // user on OpenWrt. Upstream requires a non-root engine; here root is
    // required instead, plus the executable hash binding.
    if peer.uid != 0 {
        return Err("engine peer is not root".to_string());
    }
    let exe = std::fs::read_link(format!("/proc/{}/exe", peer.process_id))
        .map_err(|e| format!("read peer exe: {e}"))?;
    if exe != engine_path {
        return Err(format!(
            "engine path mismatch: {} != {}",
            exe.display(),
            engine_path.display()
        ));
    }
    let digest = sha256_file(&exe)?;
    if digest != record.engine_sha256 {
        return Err("engine executable hash does not match install record".to_string());
    }
    Ok(peer)
}

fn serve_connection(socket: UnixStream, agent: Arc<Agent>) {
    let peer = match authenticate_peer(&socket, &agent.record, &agent.engine_path) {
        Ok(p) => p,
        Err(e) => {
            log(&format!("connection rejected: {e}"));
            return;
        }
    };
    if let Err(e) = socket.set_read_timeout(Some(Duration::from_secs(60))) {
        log(&format!("set read timeout: {e}"));
        return;
    }
    if let Err(e) = socket.set_write_timeout(Some(Duration::from_secs(5))) {
        log(&format!("set write timeout: {e}"));
        return;
    }
    loop {
        let frame = match unix_fd::receive_frame(&socket, peer) {
            Ok(f) => f,
            Err(_) => return,
        };
        let request: AgentRequest = match decode_frame(frame.bytes.into()) {
            Ok(r) => r,
            Err(e) => {
                log(&format!("bad agent frame: {e}"));
                return;
            }
        };
        let (response, out_fd) = agent.dispatch(request, frame.descriptor);
        let bytes = match encode_frame_vec(&response) {
            Ok(b) => b,
            Err(e) => {
                log(&format!("encode response: {e}"));
                return;
            }
        };
        if unix_fd::send_frame(&socket, &bytes, out_fd.as_ref()).is_err() {
            return;
        }
    }
}

fn wan_gateway(iface: &str) -> Option<String> {
    let content = std::fs::read_to_string("/proc/net/route").ok()?;
    for line in content.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() > 2 && fields[0] == iface && fields[1] == "00000000" {
            let gw_hex = u32::from_str_radix(fields[2], 16).ok()?;
            let bytes = gw_hex.to_le_bytes();
            return Some(format!(
                "{}.{}.{}.{}",
                bytes[0], bytes[1], bytes[2], bytes[3]
            ));
        }
    }
    None
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    // SAFETY: PR_SET_DUMPABLE takes one integer flag and no pointers.
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let record_bytes = std::fs::read(&args.install_record)
        .map_err(|e| format!("read install record {}: {e}", args.install_record.display()))?;
    let record: InstallRecord =
        serde_json::from_slice(&record_bytes).map_err(|e| format!("parse install record: {e}"))?;
    record
        .validate()
        .map_err(|e| format!("install record: {e}"))?;
    let engine_path = args.engine_path.clone();
    // The record binds the engine hash; the path check binds the location.
    let _ = sha256_file(&engine_path)
        .map_err(|e| format!("engine binary {} unreadable: {e}", engine_path.display()))?;

    let wan = match &args.wan_if {
        Some(name) => {
            let index = unsafe { libc::if_nametoindex(name.as_ptr() as *const libc::c_char) };
            if index == 0 {
                return Err(format!("WAN interface {name} not found").into());
            }
            Some((index, name.clone()))
        }
        None => default_route_iface(),
    };
    let wan_gateway = wan.as_ref().and_then(|(_, name)| wan_gateway(name));

    // /run/usque must be root-owned without group/other write, like upstream.
    std::fs::create_dir_all("/run/usque")?;
    #[cfg(unix)]
    std::fs::set_permissions("/run/usque", std::fs::Permissions::from_mode(0o755))?;
    let _ = std::fs::remove_file(&args.socket);
    let listener = UnixListener::bind(&args.socket)?;
    #[cfg(unix)]
    std::fs::set_permissions(&args.socket, std::fs::Permissions::from_mode(0o600))?;
    log(&format!(
        "usque-router-agent listening on {} (wan={:?}, table={}, fwmark=0x{:x})",
        args.socket.display(),
        wan,
        args.route_table,
        args.fwmark
    ));
    let agent = Arc::new(Agent {
        tun_name: args.tun_name,
        route_table: args.route_table,
        fwmark: args.fwmark,
        engine_path,
        record,
        state: Mutex::new(State::new(wan, wan_gateway)),
    });
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                let agent = Arc::clone(&agent);
                std::thread::spawn(move || serve_connection(stream, agent));
            }
            Err(e) => {
                log(&format!("accept failed: {e}"));
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}
