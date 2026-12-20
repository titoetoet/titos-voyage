#!/bin/sh
# koa2-ssh-wifi.sh – first SSH on the Kindle Oasis 2, over Wi-Fi, before Tito is installed.
# Run from the scriptlet documents/koa2-ssh-wifi.sh (copied to /mnt/us/tito-koa2/ssh-wifi.sh).
#
# The KOA2 has no Jobman (FW < 5.16.3), so deploy/build-dropbear-koa2.sh builds Jobman's dropbear
# and it's laid out as Jobman would: /mnt/us/jobman/bin/dropbearmulti, host keys and
# authorized_keys in /mnt/us/jobman/ssh/etc/dropbear, config.toml next to it. The daemon is
# started exactly as usb-ssh.sh's start_ours does (copy on /var/local/usb-ssh, -K 15, the same
# pid file, key-only -s, $WIFI marker), so Tito's usb-ssh.sh takes it over as its own later.
#   ssh-wifi.sh        start (or restart) it, open port 22 on wlan0, show the address
#   ssh-wifi.sh off    stop it and close the port
export PATH="/usr/bin:/bin:/usr/sbin:/sbin:$PATH"
JOBMAN=/mnt/us/jobman
KEYS=$JOBMAN/ssh/etc/dropbear/authorized_keys
DB_DIR=/var/local/usb-ssh
DB=$DB_DIR/dropbearmulti
DB_PIDFILE=/tmp/usb-ssh-dropbear.pid
LOG=/mnt/us/tito-koa2/ssh.log
PORT=22

say() { # line text
	echo "$(date) $2" >> "$LOG"
	eips 1 "$1" "$2                                        " > /dev/null 2>&1
}

stop_ours() {
	pid=
	read -r pid < "$DB_PIDFILE" 2> /dev/null
	[ -n "$pid" ] && kill "$pid" 2> /dev/null
	rm -f "$DB_PIDFILE"
	while iptables -D INPUT -i wlan0 -p tcp --dport "$PORT" -j ACCEPT 2> /dev/null ; do : ; done
}

eips -c > /dev/null 2>&1
if [ "$1" = off ] ; then
	stop_ours
	rm -f "$DB_DIR/wifi"
	say 3 "SSH Wi-Fi: off"
	exit 0
fi

if [ ! -s "$KEYS" ] ; then
	say 3 "SSH: no $KEYS"
	say 4 "Copy your public key there over USB first."
	exit 1
fi
mkdir -p "$DB_DIR"
cmp -s "$JOBMAN/bin/dropbearmulti" "$DB" || cp -f "$JOBMAN/bin/dropbearmulti" "$DB"
chmod 755 "$DB"
stop_ours
sleep 1
touch "$DB_DIR/wifi"
setsid "$DB" dropbear -R -H/mnt/us -p"$PORT" -K 15 -P "$DB_PIDFILE" -s > /dev/null 2>> "$LOG" < /dev/null &
iptables -I INPUT -i wlan0 -p tcp --dport "$PORT" -j ACCEPT 2>> "$LOG"
sleep 2
IP=$(ifconfig wlan0 2> /dev/null | sed -n 's/.*inet addr:\([0-9.]*\).*/\1/p')
if netstat -tln 2> /dev/null | grep -q ":$PORT " ; then
	say 3 "SSH Wi-Fi: on, key-only, port $PORT"
	say 4 "Address: ${IP:-no Wi-Fi address yet (turn Wi-Fi on)}"
	say 5 "ssh -i ~/.ssh/kindle_ed25519 root@${IP:-<ip>}"
else
	say 3 "SSH: dropbear did not start, see tito-koa2/ssh.log"
fi
