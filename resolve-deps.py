#!/usr/bin/env python3
"""Resolve the full opkg dependency closure for luci-app-usque (OpenWrt 24.10).

Reads the feed Packages.gz indexes from bundles-index/ and prints one line
per package in the closure: "<name>\t<feed>\t<filename>\t<size>".
"""
import gzip
import os
import re
import sys

INDEX_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "bundles-index")
FEEDS = ["base", "luci", "packages", "routing", "kmods"]

# Never bundle these: always present on a running system.
SKIP = {"libc", "kernel"}

TARGETS = [
    "luci-base",
    "wireguard-tools",
    "kmod-wireguard",
    "curl",
    "jq",
    "ip-full",
    "openvpn-openssl",
    "microsocks",
    "tinyproxy",
    "sing-box",
    "https-dns-proxy",
]


def parse_index(path):
    """Parse a Packages.gz into {name: {version, filename, depends, provides, size}}."""
    pkgs = {}
    cur = {}
    with gzip.open(path, "rt", encoding="utf-8", errors="replace") as f:
        for line in f:
            line = line.rstrip("\n")
            if not line:
                if "Package" in cur:
                    pkgs[cur["Package"]] = cur
                cur = {}
                continue
            if ": " in line:
                k, v = line.split(": ", 1)
                cur[k] = v
    if "Package" in cur:
        pkgs[cur["Package"]] = cur
    return pkgs


def clean_dep(dep):
    """Strip version constraints and alternatives markers from one dep token."""
    dep = dep.strip()
    dep = re.sub(r"\s*\(.*\)", "", dep).strip()
    return dep


def main():
    all_pkgs = {}  # name -> (feed, fields)
    provides = {}  # virtual name -> real package name
    for feed in FEEDS:
        path = os.path.join(INDEX_DIR, f"{feed}.Packages.gz")
        if not os.path.exists(path):
            print(f"missing index {path}", file=sys.stderr)
            sys.exit(1)
        for name, fields in parse_index(path).items():
            all_pkgs.setdefault(name, (feed, fields))
            for prov in fields.get("Provides", "").split(","):
                prov = clean_dep(prov)
                if prov:
                    provides.setdefault(prov, name)

    def resolve(name):
        """Map a dependency name to a real package name."""
        if name in all_pkgs:
            return name
        return provides.get(name)

    closure = {}
    queue = list(TARGETS)
    missing = []
    while queue:
        name = queue.pop(0)
        real = resolve(name)
        if real is None:
            if name not in missing:
                missing.append(name)
            continue
        if real in closure or real in SKIP:
            continue
        feed, fields = all_pkgs[real]
        closure[real] = (feed, fields)
        deps = fields.get("Depends", "")
        for alt_group in deps.split(","):
            # alternatives separated by '|': take the first resolvable one
            chosen = None
            for alt in alt_group.split("|"):
                cand = resolve(clean_dep(alt))
                if cand is not None and cand not in SKIP:
                    chosen = cand
                    break
            if chosen:
                queue.append(chosen)

    if missing:
        print("MISSING: " + ", ".join(missing), file=sys.stderr)

    total = 0
    for name in sorted(closure):
        feed, fields = closure[name]
        size = int(fields.get("Size", "0") or 0)
        total += size
        print(f"{name}\t{feed}\t{fields.get('Filename', '')}\t{size}")
    print(f"# {len(closure)} packages, total {total / 1024 / 1024:.1f} MiB", file=sys.stderr)


if __name__ == "__main__":
    main()
