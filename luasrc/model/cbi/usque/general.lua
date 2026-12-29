-- OpenWrt 24.10 的 ucode 桥接环境里没有全局翻译函数 _，没有就退回原文。
local _ = _ or function(s) return s end

map = Map("usque", _("Usque WARP - 通用"), _("对应原应用的首页设置：账号、出口地区与传输参数。"))
local uci = require("luci.model.uci").cursor()

s = map:section(NamedSection, "global", "usque", _("服务"))
s.addremove = false
o = s:option(Flag, "enabled", _("启用"))
o.rmempty = false
o = s:option(ListValue, "tunnel_mode", _("隧道模式"))
o:value("masque", _("MASQUE（原版引擎，默认）"))
o:value("wireguard", _("WireGuard（原生，备用）"))
o.description = _("MASQUE 走原版 Rust 引擎经 QUIC 连接 Cloudflare；WireGuard 走 OpenWrt 原生 wg 接 WARP。")
o = s:option(Value, "account", _("当前账号"))
uci:foreach("usque", "account", function(st)
	o:value(st[".name"], st.name or st[".name"])
end)

s = map:section(NamedSection, "exit", "exit", _("出口地区"))
s.addremove = false
o = s:option(ListValue, "region", _("WARP 出口地区"))
o:value("auto", _("自动"))
for _, cc in ipairs({"US", "JP", "SG", "HK", "TW", "KR", "DE", "GB", "NL", "AU", "CA", "FR", "IN", "BR"}) do
	o:value(cc, cc)
end
o = s:option(Value, "endpoint", _("指定节点"))
o:value("auto", _("自动"))
o.description = _("留空或 auto 为自动选择；也可填入节点订阅里测速最快的节点地址。")
o = s:option(ListValue, "ip_preference", _("节点 IP 偏好"))
o:value("auto", _("自动"))
o:value("v4", "IPv4")
o:value("v6", "IPv6")

s = map:section(NamedSection, "exit", "exit", _("MASQUE 出口 IP 选择"))
s.addremove = false
o = s:option(ListValue, "endpoint_selection", _("端点选择"))
o:value("automatic", _("自动（由引擎观测选择）"))
o:value("custom", _("手动指定出口 IP"))
o.description = _("手动模式下 MASQUE 会话直接连接下面指定的 Cloudflare 边缘 IP（QUIC 443 端口）。")
o = s:option(Value, "endpoint_ipv4", _("出口 IPv4"))
o.datatype = "ip4addr"
o.default = "162.159.198.2"
o:depends("endpoint_selection", "custom")
o = s:option(Value, "endpoint_ipv6", _("出口 IPv6"))
o.datatype = "ip6addr"
o.default = "2606:4700:103::2"
o:depends("endpoint_selection", "custom")
o = s:option(Value, "endpoint_port", _("出口端口"))
o.datatype = "port"
o.default = "443"
o:depends("endpoint_selection", "custom")
o = s:option(Value, "endpoint_sni", _("SNI"))
o.default = "speed.cloudflare.com"
o:depends("endpoint_selection", "custom")
o = s:option(ListValue, "endpoint_preset_region", _("预设出口地区（IPv6）"))
o:value("", _("不使用"))
o:value("us", _("美国 (us)"))
o:value("de", _("德国 (de)"))
o:value("fi", _("芬兰 (fi)"))
o:value("nl", _("荷兰 (nl)"))
o:value("gb", _("英国 (gb)"))
o:value("my", _("马来西亚 (my)"))
o.description = _("原版的地区预设：经 <地区>.v6.<套餐>.orangesky.dev 解析 IPv6 端点。设置后优先于手动 IP。")

s = map:section(NamedSection, "transport", "transport", _("传输"))
s.addremove = false
o = s:option(ListValue, "congestion", _("拥塞控制"))
o:value("cubic", "Cubic")
o:value("bbr", "BBRv2")
o:value("bbr3", "BBRv3（实验）")
o:value("reno", "Reno")
o.description = _("应用后通过 sysctl 设置本机 TCP 拥塞算法。")
o = s:option(Value, "mtu", _("MTU"))
o.datatype = "range(576,1500)"
o.default = "1280"
o = s:option(Value, "keepalive", _("Keepalive（秒）"))
o.datatype = "uinteger"
o.default = "25"

return map
