-- OpenWrt 24.10 的 ucode 桥接环境里没有全局翻译函数 _，没有就退回原文。
local _ = _ or function(s) return s end

map = Map("usque", _("Usque WARP - 场景"), _("对应原应用的场景：把常用网络设置（账号、链式代理、节点、出口）存成场景，一键切换。"))

s = map:section(TypedSection, "scene", _("场景"))
s.addremove = true
s.anonymous = false
s.template = "cbi/tblsection"
local uci = require("luci.model.uci").cursor()
o = s:option(Value, "name", _("场景名"))
o.rmempty = false
o = s:option(Value, "account", _("账号"))
uci:foreach("usque", "account", function(st)
	o:value(st[".name"], st.name or st[".name"])
end)
o = s:option(Value, "chain", _("链式代理"))
o:value("", _("不启用"))
o:value("openvpn", "OpenVPN")
o:value("wireguard", "WireGuard")
o:value("proton", "Proton VPN")
o:value("vpngate", "VPN Gate")
o:value("http", "HTTP")
o:value("socks5", "SOCKS5")
o = s:option(Value, "endpoint", _("节点"))
o:value("auto", _("自动"))
uci:foreach("usque", "endpoint", function(st)
	if st.host then
		o:value(st.host .. ":" .. (st.port or "2408"), st.host)
	end
end)
o = s:option(Value, "region", _("出口地区"))
o:value("auto", _("自动"))
for _, cc in ipairs({"US", "JP", "SG", "HK", "TW", "KR", "DE", "GB", "NL", "AU", "CA", "FR"}) do
	o:value(cc, cc)
end
o = s:option(ListValue, "ip_preference", _("节点 IP 偏好"))
o:value("auto", _("自动"))
o:value("v4", "IPv4")
o:value("v6", "IPv6")

btn = s:option(Button, "_apply", _("应用"))
btn.inputstyle = "apply"
btn.write = function(self, section)
	luci.sys.call("/usr/bin/usque-control apply-scene '" .. section .. "' >/dev/null 2>&1")
end

return map
