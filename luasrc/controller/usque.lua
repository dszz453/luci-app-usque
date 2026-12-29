-- luci-app-usque controller
-- Pages mirror the Usque app screens: Home, Proxy, Profiles (scenes),
-- Chain proxy, Exit region, Network quality, Diagnostics, Routing,
-- Accounts, Settings.
module("luci.controller.usque", package.seeall)

-- OpenWrt 24.10 的 ucode 桥接环境里没有全局翻译函数 _，没有就退回原文。
local _ = _ or function(s) return s end

function index()
	local page

	entry({"admin", "services", "usque"}, firstchild(), _("Usque WARP"), 60)
	entry({"admin", "services", "usque", "status"}, template("usque/status"), _("首页"), 1)
	entry({"admin", "services", "usque", "general"}, cbi("usque/general"), _("通用"), 10)
	entry({"admin", "services", "usque", "proxy"}, cbi("usque/proxy"), _("代理"), 20)
	entry({"admin", "services", "usque", "routing"}, cbi("usque/routing"), _("路由与分流"), 30)
	entry({"admin", "services", "usque", "chain"}, cbi("usque/chain"), _("链式代理"), 40)
	entry({"admin", "services", "usque", "endpoints"}, cbi("usque/endpoints"), _("节点订阅"), 50)
	entry({"admin", "services", "usque", "scenes"}, cbi("usque/scenes"), _("场景"), 60)
	entry({"admin", "services", "usque", "accounts"}, cbi("usque/accounts"), _("账号"), 70)
	entry({"admin", "services", "usque", "diagnostics"}, template("usque/diagnostics"), _("诊断"), 80)
	entry({"admin", "services", "usque", "settings"}, cbi("usque/settings"), _("设置"), 90)

	-- JSON endpoints used by the status / diagnostics pages
	page = entry({"admin", "services", "usque", "api", "status"}, call("api_status"))
	page.leaf = true
	page = entry({"admin", "services", "usque", "api", "diag"}, call("api_diag"))
	page.leaf = true
	page = entry({"admin", "services", "usque", "api", "connect"}, call("api_connect"))
	page.leaf = true
	page = entry({"admin", "services", "usque", "api", "disconnect"}, call("api_disconnect"))
	page.leaf = true
	page = entry({"admin", "services", "usque", "api", "endpoints_test"}, call("api_endpoints_test"))
	page.leaf = true
end

local function json_out(t)
	luci.http.prepare_content("application/json")
	luci.http.write(luci.json.encode(t))
end

function api_status()
	local out = luci.sys.exec("/usr/bin/usque-control status-json 2>/dev/null")
	local ok, t = pcall(luci.json.decode, out)
	if not ok or type(t) ~= "table" then
		t = { running = false, error = "status failed" }
	end
	json_out(t)
end

function api_diag()
	local kind = luci.http.formvalue("kind") or "quick"
	local out = luci.sys.exec("/usr/bin/usque-diag " .. kind .. " 2>/dev/null")
	local ok, t = pcall(luci.json.decode, out)
	if not ok or type(t) ~= "table" then
		t = { ok = false, error = "diag failed" }
	end
	json_out(t)
end

function api_connect()
	luci.sys.call("/etc/init.d/usque start >/dev/null 2>&1 &")
	json_out({ ok = true })
end

function api_disconnect()
	luci.sys.call("/etc/init.d/usque stop >/dev/null 2>&1 &")
	json_out({ ok = true })
end

function api_endpoints_test()
	luci.sys.call("/usr/bin/usque-control test-endpoints >/dev/null 2>&1 &")
	json_out({ ok = true })
end
