-- OpenWrt 24.10 的 ucode 桥接环境里没有全局翻译函数 _，没有就退回原文。
local _ = _ or function(s) return s end

map = Map("usque", _("Usque WARP - 节点订阅"), _("对应原应用的节点订阅：导入 HTTPS 明文 MASQUE 节点列表，按 WARP 账号等级匹配，实测握手延迟后快速切换。"))

s = map:section(TypedSection, "subscription", _("订阅"))
s.addremove = true
s.anonymous = false
s.template = "cbi/tblsection"
o = s:option(Value, "url", _("订阅地址"))
o.rmempty = false
o = s:option(ListValue, "tier", _("账号等级"))
o:value("free", "Free")
o:value("plus", "WARP+")
o:value("teams", "Zero Trust")
o = s:option(Flag, "enabled", _("启用"))
o.rmempty = false

s = map:section(TypedSection, "endpoint", _("已发现节点"))
s.addremove = false
s.anonymous = true
s.template = "cbi/tblsection"
o = s:option(Value, "host", _("节点"))
o.readonly = true
o = s:option(Value, "port", _("端口"))
o.readonly = true
o = s:option(Value, "country", _("国家"))
o.readonly = true
o = s:option(Value, "latency", _("延迟 ms"))
o.readonly = true
o = s:option(Flag, "selected", _("选用"))
o.rmempty = false

s = map:section(NamedSection, "global", "usque", _("操作"))
s.addremove = false
btn = s:option(Button, "_update", _("更新订阅并测速"))
btn.inputstyle = "apply"
btn.write = function(self, section)
	luci.sys.call("/usr/bin/usque-control fetch-subscriptions >/dev/null 2>&1; /usr/bin/usque-control test-endpoints >/dev/null 2>&1 &")
end

return map
