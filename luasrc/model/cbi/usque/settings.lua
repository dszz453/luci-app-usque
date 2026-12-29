-- OpenWrt 24.10 的 ucode 桥接环境里没有全局翻译函数 _，没有就退回原文。
local _ = _ or function(s) return s end

map = Map("usque", _("Usque WARP - 设置"), _("高级设置、组件管理与关于。"))

s = map:section(NamedSection, "global", "usque", _("组件与维护"))
s.addremove = false
btn = s:option(Button, "_deps", _("安装可选组件"))
btn.inputstyle = "apply"
btn.description = _("安装 OpenVPN、microsocks、tinyproxy、sing-box、https-dns-proxy（需要 opkg 软件源）。")
btn.write = function(self, section)
	luci.sys.call("/usr/bin/usque-deps >/tmp/usque-deps.log 2>&1 &")
end
btn = s:option(Button, "_bundle", _("安装内置依赖包"))
btn.inputstyle = "apply"
btn.description = _("安装本插件自带的依赖包（/usr/share/usque/bundles），离线也能装；已安装的会自动跳过。")
btn.write = function(self, section)
	luci.sys.call("/usr/bin/usque-install-bundle >/tmp/usque-bundle.log 2>&1 &")
end
btn = s:option(Button, "_restart", _("重启服务"))
btn.inputstyle = "reload"
btn.write = function(self, section)
	luci.sys.call("/etc/init.d/usque restart >/dev/null 2>&1 &")
end
o = s:option(DummyValue, "version", _("版本"))
o.cfgvalue = function(self, section) return "luci-app-usque 0.4.1-1 (all)" end
o = s:option(DummyValue, "about", _("关于"))
o.rawhtml = true
o.cfgvalue = function(self, section)
	return _("非官方 Cloudflare WARP 客户端的 OpenWrt 移植，参照 usque-app v0.4.1（MIT）。与 Cloudflare, Inc. 无关联，未获其赞助或认可。")
end

return map
