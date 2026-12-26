#!/bin/bash
# Gives a Mac's runners the LAN compile cache (docs/self-hosted-runners.md,
# "The compile cache on a Mac"). Run it on the Mac, as the user the runners
# or Tart VMs run as:
#
#   install.sh forward [HOST:PORT]        runners on the Mac itself
#   install.sh tunnel VM... [HOST:PORT]   runners in the Mac's Tart VMs
#
# HOST:PORT is the cache, garage.localdomain:3900 by default. Either way the
# runners then reach it at 127.0.0.1:3900, which their SCCACHE_ENDPOINT
# names. Running it again updates the scripts and restarts the agents.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
mode=${1:-}
shift || true
target=garage.localdomain:3900
vms=()
for arg in "$@"; do
  if [[ $arg == *:* ]]; then target=$arg; else vms+=("$arg"); fi
done

agents=$HOME/Library/LaunchAgents
mkdir -p "$HOME/.local/bin" "$agents"

# plist LABEL PROGRAM ARG...: writes and (re)loads a login agent kept alive.
plist() {
  local label=$1 file="$agents/$1.plist" arg
  shift
  {
    echo '<?xml version="1.0" encoding="UTF-8"?>'
    echo '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">'
    echo "<plist version=\"1.0\"><dict><key>Label</key><string>$label</string>"
    printf '<key>ProgramArguments</key><array>'
    for arg in "$@"; do printf '<string>%s</string>' "$arg"; done
    echo '</array>'
    echo '<key>RunAtLoad</key><true/><key>KeepAlive</key><true/>'
    echo "<key>StandardErrorPath</key><string>/tmp/$label.log</string></dict></plist>"
  } > "$file"
  launchctl bootout "gui/$(id -u)" "$file" 2>/dev/null || true
  launchctl bootstrap "gui/$(id -u)" "$file"
  echo "loaded $label"
}

case $mode in
  forward)
    install -m 755 "$here/sccache-lan-forward" "$HOME/.local/bin/sccache-lan-forward"
    plist com.moonframe.sccache-forward /usr/bin/python3 \
      "$HOME/.local/bin/sccache-lan-forward" 3900 "${target%:*}" "${target##*:}"
    ;;
  tunnel)
    [[ ${#vms[@]} -gt 0 ]] || { echo "usage: $0 tunnel VM... [HOST:PORT]" >&2; exit 2; }
    install -m 755 "$here/tart-cache-tunnel" "$HOME/.local/bin/tart-cache-tunnel"
    [[ -f $HOME/.ssh/tart_tunnel ]] ||
      ssh-keygen -q -t ed25519 -N '' -C tart-cache-tunnel -f "$HOME/.ssh/tart_tunnel"
    for vm in "${vms[@]}"; do
      plist "com.moonframe.tart-cache-tunnel.$vm" /bin/bash \
        "$HOME/.local/bin/tart-cache-tunnel" "$vm" "$target"
    done
    echo "Each VM's admin user must accept this key (~/.ssh/authorized_keys):"
    cat "$HOME/.ssh/tart_tunnel.pub"
    ;;
  *)
    sed -n '2,11p' "$0" | sed 's/^# \{0,1\}//'
    exit 2
    ;;
esac
