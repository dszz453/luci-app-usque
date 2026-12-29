-- OpenWrt 24.10 的 ucode 桥接环境里没有全局翻译函数 _，没有就退回原文。
local _ = _ or function(s) return s end

map = Map("usque", _("Usque WARP - 路由与分流"), _("对应原应用的绕过设置：直连、拦截、代理规则，广告规则与按国家直连，以及加密 DNS。"))

s = map:section(NamedSection, "routing", "routing", _("路由规则"))
s.addremove = false
o = s:option(ListValue, "mode", _("默认模式"))
o:value("proxy", _("代理（默认走 WARP）"))
o:value("direct", _("直连（默认走本地网络）"))
o = s:option(Flag, "ads_block", _("广告拦截规则"))
o.rmempty = false
o.description = _("拦截常见广告域名（解析后加入拦截集合）。")
o = s:option(DynamicList, "direct_domain", _("直连域名"))
o.description = _("匹配的域名走本地网络，不进 WARP。")
o = s:option(DynamicList, "direct_cidr", _("直连 CIDR"))
o = s:option(DynamicList, "reject_domain", _("拦截域名"))
o = s:option(DynamicList, "reject_cidr", _("拦截 CIDR"))
o = s:option(DynamicList, "proxy_domain", _("代理域名"))
o = s:option(DynamicList, "proxy_cidr", _("代理 CIDR"))
o = s:option(DynamicList, "geo_direct", _("按国家直连"))
o.description = _("填国家代码，如 CN、US；对应地区的 IP 直连。需要 GeoIP 数据时由脚本定期解析。")

s = map:section(NamedSection, "dns", "dns", _("加密 DNS"))
s.addremove = false
o = s:option(Value, "warp_dns", _("WARP 出口 DNS"))
o.datatype = "ipaddr"
o.default = "1.1.1.1"
o = s:option(ListValue, "direct_mode", _("直连规则的 DNS"))
o:value("doh", "DoH")
o:value("dot", "DoT")
o:value("system", _("系统默认"))
o = s:option(Value, "doh_url", _("DoH 地址"))
o.default = "https://dns.cloudflare.com/dns-query"
o = s:option(Value, "dot_server", _("DoT 服务器"))
o.datatype = "ipaddr"
o.default = "1.1.1.1"

return map
