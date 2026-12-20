#!/usr/bin/env bash
# ProxyCommand for `ssh kindle`: reaches the Kindle over USB when the cable is in, else over
# Wi-Fi, finding its Wi-Fi address on its own (DHCP may hand it a new one).
#   ~/.ssh/config:  Host kindle
#                     HostKeyAlias kindle
#                     ProxyCommand ~/Projects/titos/deploy/kindle-connect.sh %p
#                     ServerAliveInterval 10
#                     ServerAliveCountMax 3      (gives up on a dead link in 30 s)
#   kindle-connect.sh [port]       connect stdin/stdout to the Kindle (what ssh runs)
#   kindle-connect.sh --find       print the address it would use
# The Wi-Fi side needs `usb-ssh.sh wifi on` on the Kindle (Titos' script; the firewall drops
# Wi-Fi otherwise). The Kindle is told apart from other SSH servers on the network by its host
# key, the one known_hosts has for the alias `kindle`, so a stranger's server is never picked.

set -u
PORT=${1:-22}
[ "$PORT" = --find ] && PORT=22
USB_IP=${KINDLE_USB_IP:-192.168.15.244}
# The known_hosts alias that tells this Kindle apart: `kindle` (Oasis 3, repo tito) or `koa2`
# (Oasis 2: ProxyCommand env KINDLE_ALIAS=koa2 .../kindle-connect.sh %p). Both use the same USB
# address, so the USB side is checked by host key too.
ALIAS=${KINDLE_ALIAS:-kindle}
CACHE=${XDG_CACHE_HOME:-$HOME/.cache}/$ALIAS-wifi-ip

open() { timeout "${2:-1}" bash -c ">/dev/tcp/$1/$PORT" 2>/dev/null; }

# Host keys (type + base64) known for the alias $ALIAS.
known_keys() { ssh-keygen -F "$ALIAS" 2>/dev/null | awk '!/^#/ {print $2" "$3}'; }

# The server at $1 shows one of the Kindle's host keys.
is_kindle() {
	local keys
	keys=$(ssh-keyscan -T 5 -p "$PORT" "$1" 2>/dev/null | awk '{print $2" "$3}')
	[ -n "$keys" ] && grep -qxF -f <(known_keys) <<<"$keys"
}

find_kindle() {
	if open "$USB_IP" && is_kindle "$USB_IP"; then echo "$USB_IP"; return; fi
	local ip
	if [ -r "$CACHE" ]; then
		ip=$(<"$CACHE")
		if [ -n "$ip" ] && open "$ip" 4 && is_kindle "$ip"; then echo "$ip"; return; fi
	fi
	# Every /24 this computer is on (but the USB link), probed at once.
	local net candidates
	for net in $(ip -4 -o addr show scope global | awk '{print $4}' | grep '/24$' | cut -d. -f1-3); do
		[ "$net" = "${USB_IP%.*}" ] && continue
		candidates+=$(for i in $(seq 1 254); do
			( open "$net.$i" && echo "$net.$i" ) &
		done; wait)$'\n'
	done
	for ip in $candidates; do
		if is_kindle "$ip"; then
			mkdir -p "${CACHE%/*}" && echo "$ip" > "$CACHE"
			echo "$ip"; return
		fi
	done
	return 1
}

if ! ip=$(find_kindle); then
	echo "kindle-connect: Kindle not found over USB or Wi-Fi (Wi-Fi on? usb-ssh.sh wifi on?)" >&2
	exit 1
fi
[ "${1:-}" = --find ] && { echo "$ip"; exit 0; }
exec socat - "TCP:$ip:$PORT,connect-timeout=5"
