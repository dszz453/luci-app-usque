-- OpenWrt 24.10 的 ucode 桥接环境里没有全局翻译函数 _，没有就退回原文。
local _ = _ or function(s) return s end

map = Map("usque", _("Usque WARP - 代理"), _("对应原应用的代理页：TUN、SOCKS5、HTTP 代理共用一条 WARP 连接，可同时开启。"))

s = map:section(NamedSection, "proxy", "proxy", _("本机代理输出"))
s.addremove = false
o = s:option(Flag, "tun", _("TUN（接管全部流量）"))
o.rmempty = false
o.description = _("开启后局域网设备流量默认经 WARP 出口，直连规则除外。")
o = s:option(Flag, "socks", _("SOCKS5 代理"))
o.rmempty = false
o = s:option(Value, "socks_addr", _("SOCKS5 监听地址"))
o.datatype = "ipaddr"
o.default = "0.0.0.0"
o = s:option(Value, "socks_port", _("SOCKS5 端口"))
o.datatype = "port"
o.default = "1080"
o = s:option(Flag, "http", _("HTTP 代理"))
o.rmempty = false
o = s:option(Value, "http_addr", _("HTTP 监听地址"))
o.datatype = "ipaddr"
o.default = "0.0.0.0"
o = s:option(Value, "http_port", _("HTTP 端口"))
o.datatype = "port"
o.default = "8080"
o = s:option(Flag, "system_proxy", _("系统代理"))
o.rmempty = false
o.description = _("将本机系统代理指向本插件的 HTTP 代理（需 HTTP 代理已开启）。")

return map
