#!/usr/bin/env bash
# Fetch pinned DNS tunnel clients and build the small Soar SOCKS5 wrapper.
#
#   packaging/dns/fetch.sh host
#
# The binaries land in target/dns-tunnels/ under the names the engine
# looks for: masterdns-client, stormdns-client, dnstt-client, vaydns-client,
# soar-client, plus their license texts.
set -euo pipefail
cd "$(dirname "$0")/../.."
cache=$PWD/target/dns-tunnels
mkdir -p "$cache"
fetch() {
  local file=$cache/$1 hash=$2 url=$3
  if ! echo "$hash  $file" | sha256sum -c --status 2>/dev/null; then
    curl -fsSL --retry 3 "$url" -o "$file.part"
    echo "$hash  $file.part" | sha256sum -c -
    mv "$file.part" "$file"
  fi
}
extract_zip_bin() {
  local archive=$1 hash=$2 url=$3 member_re=$4 out=$5
  fetch "$archive" "$hash" "$url"
  local zip=$cache/$archive
  local member
  member=$(unzip -Z1 "$zip" | grep -E "^(${member_re})$" | head -n 1 || true)
  if [[ -z "$member" ]]; then
    echo "binary matching ${member_re} not found in $archive" >&2
    exit 1
  fi
  unzip -p "$zip" "$member" > "$cache/$out.part"
  chmod 755 "$cache/$out.part"
  mv "$cache/$out.part" "$cache/$out"
}
case "${1:-host}" in
  host)
    extract_zip_bin \
      MasterDnsVPN_Client_Linux_AMD64.zip \
      af45909481dad215eb670e2d3119599c39908b38555004b5f9ef47a2acce64d3 \
      https://github.com/masterking32/MasterDnsVPN/releases/download/v2026.11.18.210322-7198b45/MasterDnsVPN_Client_Linux_AMD64.zip \
      'MasterDnsVPN_Client_Linux_AMD64_v[^/]+' masterdns-client
    extract_zip_bin \
      StormDNS_Client_Linux_AMD64.zip \
      54c84f6be3bbd00c032c165d388aa24d47367cecd0b1f5bfa9687f7525774c71 \
      https://github.com/nullroute1970/StormDNS/releases/download/v2026.05.13.223445-87348df/StormDNS_Client_Linux_AMD64.zip \
      'StormDNS_Client_Linux_AMD64_v[^/]+' stormdns-client
    fetch dnstt-client \
      79f7e3a3cade852d538f146bc7da8e263c880a644e97e2422b4beb5e9e7edeb5 \
      https://github.com/net2share/dnstt/releases/download/v1.20260501.0/dnstt-client-linux-amd64
    chmod 755 "$cache/dnstt-client"
    fetch vaydns-client \
      cbbe06f75cef7ddfb2d3155789a0954beb851e02b0ddc9d2ddc99903870ea714 \
      https://github.com/net2share/vaydns/releases/download/v0.4.1/vaydns-client-linux-amd64
    chmod 755 "$cache/vaydns-client"
    ;;
  *) exit 2 ;;
esac

if ! command -v go >/dev/null 2>&1; then
  echo "Go is required to build the Soar client wrapper" >&2
  exit 1
fi
( cd packaging/dns/soar && GOTOOLCHAIN=auto go build -trimpath -ldflags "-s -w" -o "$cache/soar-client" . )
chmod 755 "$cache/soar-client"

curl -fsSL --retry 3 "https://raw.githubusercontent.com/masterking32/MasterDnsVPN/v2026.11.18.210322-7198b45/LICENSE" -o "$cache/LICENSE.masterdns"
curl -fsSL --retry 3 "https://raw.githubusercontent.com/nullroute1970/StormDNS/v2026.05.13.223445-87348df/LICENSE" -o "$cache/LICENSE.stormdns"
curl -fsSL --retry 3 "https://raw.githubusercontent.com/net2share/dnstt/v1.20260501.0/COPYING" -o "$cache/LICENSE.dnstt"
curl -fsSL --retry 3 "https://raw.githubusercontent.com/net2share/vaydns/v0.4.1/COPYING" -o "$cache/LICENSE.vaydns"
curl -fsSL --retry 3 "https://raw.githubusercontent.com/getlantern/soar/v0.2.6/LICENSE" -o "$cache/LICENSE.soar"
