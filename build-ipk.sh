#!/bin/sh
# Build luci-app-usque_0.4.1-1_all.ipk from this source tree.
# No OpenWrt SDK needed: assembles the ipk as a gzip-compressed tarball
# (./debian-binary, ./data.tar.gz, ./control.tar.gz), the format OpenWrt
# 24.10 uses; 24.10 opkg rejects the old ar archive format.
set -e
PKG=luci-app-usque
VER=0.4.1-1
ARCH=all
SRC=$(cd "$(dirname "$0")" && pwd)
OUT="$SRC/${PKG}_${VER}_${ARCH}.ipk"
STAGE=$(mktemp -d)
CTRL=$(mktemp -d)
trap 'rm -rf "$STAGE" "$CTRL"' EXIT

mkdir -p "$STAGE/usr/lib/lua/luci/controller" \
	"$STAGE/usr/lib/lua/luci/model/cbi/usque" \
	"$STAGE/usr/lib/lua/luci/view/usque"
cp "$SRC/luasrc/controller/usque.lua" "$STAGE/usr/lib/lua/luci/controller/"
cp "$SRC/luasrc/model/cbi/usque/"*.lua "$STAGE/usr/lib/lua/luci/model/cbi/usque/"
cp "$SRC/luasrc/view/usque/"*.htm "$STAGE/usr/lib/lua/luci/view/usque/"
cp -a "$SRC/root/." "$STAGE/"

chmod 755 "$STAGE/etc/init.d/usque" "$STAGE/usr/bin/"* "$STAGE/etc/uci-defaults/luci-app-usque"
chmod 644 "$STAGE/etc/config/usque" "$STAGE/usr/share/rpcd/acl.d/luci-app-usque.json"

cat > "$CTRL/control" <<EOF
Package: $PKG
Version: $VER
Architecture: $ARCH
Maintainer: Kit
License: MIT
Section: luci
Description: Usque WARP client for OpenWrt (LuCI) - WARP via WireGuard,
 SOCKS5/HTTP proxy, chain proxy, routing rules, scenes and diagnostics,
 mirroring usque-app v0.4.1.
Depends: libc
Source: https://github.com/GeorgeXie2333/usque-app
EOF
printf '%s\n' "/etc/config/usque" > "$CTRL/conffiles"
cat > "$CTRL/postinst" <<'EOF'
#!/bin/sh
mkdir -p /etc/usque
[ -x /etc/init.d/usque ] && /etc/init.d/usque enable >/dev/null 2>&1
# install bundled dependencies in the background (tolerant of failures)
( /usr/bin/usque-install-bundle >/tmp/usque-bundle.log 2>&1 & )
exit 0
EOF
chmod 755 "$CTRL/postinst"

printf '2.0\n' > "$CTRL/debian-binary"
(cd "$STAGE" && tar --owner=0 --group=0 --numeric-owner -czf "$CTRL/data.tar.gz" .)
(cd "$CTRL" && tar --owner=0 --group=0 --numeric-owner -czf control.tar.gz control conffiles postinst)
rm -f "$OUT"
# OpenWrt 24.10 packages are gzip-compressed tarballs, not ar archives.
(cd "$CTRL" && tar --owner=0 --group=0 --numeric-owner -czf "$OUT" ./debian-binary ./data.tar.gz ./control.tar.gz)
echo "built $OUT"
ls -l "$OUT"
