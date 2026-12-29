-- OpenWrt 24.10 的 ucode 桥接环境里没有全局翻译函数 _，没有就退回原文。
local _ = _ or function(s) return s end

map = Map("usque", _("Usque WARP - 链式代理"), _("对应原应用的链式代理：从 WARP 出口再经 OpenVPN、WireGuard、Proton VPN、VPN Gate、HTTP 或 SOCKS5 出去。"))

s = map:section(NamedSection, "chain", "chain", _("链式出口"))
s.addremove = false
o = s:option(Flag, "enabled", _("启用链式代理"))
o.rmempty = false
o = s:option(ListValue, "type", _("类型"))
o:value("none", _("关闭"))
o:value("openvpn", "OpenVPN")
o:value("wireguard", "WireGuard")
o:value("proton", "Proton VPN")
o:value("vpngate", "VPN Gate")
o:value("http", "HTTP")
o:value("socks5", "SOCKS5")
o = s:option(Value, "name", _("名称"))
o = s:option(Value, "server", _("服务器"))
o = s:option(Value, "port", _("端口"))
o.datatype = "port"
o = s:option(Value, "username", _("用户名"))
o = s:option(Value, "password", _("密码"))
o.password = true
o = s:option(Value, "config_file", _("配置文件路径"))
o.default = "/etc/usque/chain.conf"
o.description = _("OpenVPN / WireGuard 链式出口的配置文件路径。")

o = s:option(TextValue, "config_text", _("配置内容"))
o.rows = 10
o.description = _("把 .ovpn 或 WireGuard 配置全文粘贴到这里，保存后写入上面的配置文件路径。")
o.cfgvalue = function(self, section)
	local f = io.open("/etc/usque/chain.conf", "r")
	if f then
		local c = f:read("*a")
		f:close()
		return c
	end
	return ""
end
o.write = function(self, section, value)
	local f = io.open("/etc/usque/chain.conf", "w")
	if f then
		f:write(value or "")
		f:close()
	end
end
o.remove = function(self, section) end

s = map:section(NamedSection, "vpngate", "vpngate", _("VPN Gate 节点"))
s.addremove = false
o = s:option(DummyValue, "list", _("节点列表"))
o.rawhtml = true
o.cfgvalue = function(self, section)
	local f = io.open("/tmp/usque-vpngate-list.txt", "r")
	if f then
		local c = f:read("*a")
		f:close()
		if c and c ~= "" then
			return "<pre style='white-space:pre-wrap'>" .. luci.util.pcdata(c) .. "</pre>"
		end
	end
	return _("尚未获取，点击下方按钮拉取。")
end
btn = s:option(Button, "_fetch", _("获取 VPN Gate 节点列表"))
btn.inputstyle = "apply"
btn.write = function(self, section)
	luci.sys.call("/usr/bin/usque-vpngate list >/tmp/usque-vpngate-list.txt 2>&1")
end

return map
