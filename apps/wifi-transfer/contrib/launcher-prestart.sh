# The port, on every interface (Wi-Fi included), only while Wi-Fi Transfer runs.
PORT_RULE="INPUT -p tcp --dport 8080 -j ACCEPT"
close_port() {
	# shellcheck disable=SC2086
	while iptables -C $PORT_RULE 2> /dev/null ; do iptables -D $PORT_RULE ; done
}
# The app killed in any way, this script carries on to launcher-poststop.sh, which closes
# it. This script stopped itself (HUP when the SSH session that started it drops, INT, TERM)
# would never get there: close it on the way out (once the app has quit: the shell waits
# for it before running a trap). Only KILL can't be caught.
trap close_port EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
# shellcheck disable=SC2086
iptables -C $PORT_RULE 2> /dev/null || iptables -I $PORT_RULE
