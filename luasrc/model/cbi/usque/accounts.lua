-- OpenWrt 24.10 的 ucode 桥接环境里没有全局翻译函数 _，没有就退回原文。
local _ = _ or function(s) return s end

map = Map("usque", _("Usque WARP - 账号"), _("对应原应用的账号管理：注册 Consumer WARP 账号（可选 WARP License Key），或导入 config.json；同一时间只有一个账号连接。"))

s = map:section(TypedSection, "account", _("账号"))
s.addremove = true
s.anonymous = false
s.template = "cbi/tblsection"
o = s:option(Value, "name", _("名称"))
o.rmempty = false
o = s:option(ListValue, "tier", _("等级"))
o:value("free", "Free")
o:value("plus", "WARP+")
o:value("teams", "Zero Trust")
o = s:option(Value, "license_key", _("WARP License Key"))
o.password = true
o = s:option(Value, "device_id", _("设备 ID"))
o.readonly = true
o = s:option(Value, "ipv4", "IPv4")
o.readonly = true
o = s:option(Value, "ipv6", "IPv6")
o.readonly = true

s = map:section(NamedSection, "global", "usque", _("操作"))
s.addremove = false
btn = s:option(Button, "_register", _("注册新账号"))
btn.inputstyle = "apply"
btn.description = _("向 Cloudflare 注册一个新的 Consumer WARP 账号并保存到本机。")
btn.write = function(self, section)
	luci.sys.call("/usr/bin/usque-warp register >/tmp/usque-register.log 2>&1")
end
o = s:option(TextValue, "config_json", _("导入 config.json"))
o.rows = 8
o.description = _("把 usque 或其他客户端导出的 config.json 全文粘贴到这里，保存后导入为新账号（凭据为明文，请勿外传）。")
o.cfgvalue = function(self, section) return "" end
o.write = function(self, section, value)
	if value and value ~= "" then
		local f = io.open("/tmp/usque-import.json", "w")
		if f then
			f:write(value)
			f:close()
			luci.sys.call("/usr/bin/usque-warp import /tmp/usque-import.json >/tmp/usque-import.log 2>&1; rm -f /tmp/usque-import.json")
		end
	end
end
o.remove = function(self, section) end

return map
