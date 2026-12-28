include $(TOPDIR)/rules.mk

PKG_NAME:=luci-app-usque
PKG_VERSION:=0.4.1
PKG_RELEASE:=1
PKG_LICENSE:=MIT

LUCI_TITLE:=Usque WARP 客户端
# Runtime dependencies are bundled inside the package (see bundles/ and
# usque-install-bundle); only libc is declared so the package also
# installs offline.
LUCI_DEPENDS:=+libc
LUCI_PKGARCH:=all

include $(TOPDIR)/feeds/luci/luci.mk

# call BuildPackage - luci.mk handles it
