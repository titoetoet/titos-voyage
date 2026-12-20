#! /bin/sh
# Battery and Wi-Fi while Titos' loop runs: started by titos.sh (`setsid sh scripts/power-watch.sh`
# from /var/local/titos), stopped by `power-watch.sh stop` when the loop ends. One at a time: a
# new copy stops the others first (with this script: a deploy brings a new one). Both with
# SIGKILL: a shell started from SSH (a deploy, titos.sh started by hand) inherits SIGTERM blocked
# (SigBlk 4003, see stop_watchers in usb-ssh.sh), so a TERM never reaches it.
#
# - At every screen saver on and off (powerd's goingToScreenSaver / outOfScreenSaver), one line in
#   battery.log: `<epoch> sleep|wake <battery %> <charging 0|1> <date>`. Settings → Power reads it
#   (the drain while asleep). Kept below 64 KB (the last 1000 lines).
# - Wi-Fi off (scripts/wifi-disable.sh) when the Kindle goes to sleep, and on again
#   (scripts/wifi-enable.sh) as soon as it wakes up when it was on then; and off after WIFI_IDLE_MIN
#   idle minutes: wlan0 received and sent less than IDLE_BYTES that minute. Never while an SSH
#   session over Wi-Fi is open (Wi-Fi off cuts it), nor while Wi-Fi Transfer runs. SSH over Wi-Fi
#   chosen (Tools → SSH Wi-Fi) keeps it on when idle, the Kindle being there to be reached, but
#   not asleep: a suspended Kindle can't be reached anyway, and Wi-Fi kept on all night was the
#   Oasis 2's battery gone in a day or two (2026-12-18). It's on again at the wake-up, SSH with it.
# - Every ALIVE_MIN minutes awake (10), one line in alive.log, written out at once (sync):
#   `<epoch> alive|start <uptime s> <battery %> <date>`. After a freeze, the last line says until when
#   the Kindle ran; the uptime lines it up with the kernel's own log (PRINTKBUF in
#   /var/local/log/messages_*, whose times are seconds since boot). Nothing while asleep (no ticks):
#   battery.log's sleep and wake lines fill the gaps. Kept below 32 KB (the last 500 lines).
#   (docs/pw12/PORT.md §8.)
# - No suspend while the USB cable carries SSH or the drive (usb-ssh.sh `watch` keeps
#   /tmp/usb-ssh-awake then): powerd's readyToSuspend is answered with deferSuspend, so the Kindle
#   stays in its screen saver (frontlight off) and the USB gadget stays up. One line in info.log
#   per screen saver.
#
# power.conf (Settings → Power writes it), KEY=value lines:
#   WIFI_IDLE_MIN=15       minutes, 0 = never
#   WIFI_OFF_ON_SLEEP=1    1 = Wi-Fi off when the Kindle goes to sleep
#   IDLE_BYTES=16384       below this (rx + tx, one minute) the minute is idle
#
# Every path can be overridden for tests on a PC (stubs of lipc-* on PATH):
#   POWER_DIR (/var/local/titos), POWER_PID, NET_DEV, BATT_CAPACITY, CHARGER_STATUS, SSH_WIFI,
#   WIFI_DISABLE, WIFI_ENABLE, WIFI_SLEPT, TICK (seconds in a "minute"), SUSPEND_HOLD, SUSPEND_DEFER (seconds),
#   ALIVE (alive.log), ALIVE_MIN (minutes, 0 = no alive lines).

DIR=${POWER_DIR:-/var/local/titos}
PID_FILE=${POWER_PID:-/tmp/power-watch.pid}
CONF=$DIR/power.conf
LOG=$DIR/battery.log
NET_DEV=${NET_DEV:-/proc/net/dev}
# Oasis 3: MAX77796. Paperwhite 12: BD71827 (capacity and status in one folder). Voyage: MAX77696,
# its "wario" driver (the level, and 0/1 for charging; battery() asks powerd first anyway).
if [ -d /sys/class/power_supply/bd71827_bat ] && [ ! -d /sys/class/power_supply/max77796-battery ] ; then
	BATT_CAPACITY=${BATT_CAPACITY:-/sys/class/power_supply/bd71827_bat/capacity}
	CHARGER_STATUS=${CHARGER_STATUS:-/sys/class/power_supply/bd71827_bat/status}
elif [ -d /sys/devices/system/wario_battery ] && [ ! -d /sys/class/power_supply/max77796-battery ] ; then
	BATT_CAPACITY=${BATT_CAPACITY:-/sys/devices/system/wario_battery/wario_battery0/battery_capacity}
	CHARGER_STATUS=${CHARGER_STATUS:-/sys/devices/system/wario_charger/wario_charger0/charging}
fi
BATT_CAPACITY=${BATT_CAPACITY:-/sys/class/power_supply/max77796-battery/capacity}
CHARGER_STATUS=${CHARGER_STATUS:-/sys/class/power_supply/max77796-charger/status}
# There while SSH over Wi-Fi is chosen (usb-ssh.sh wifi on).
SSH_WIFI=${SSH_WIFI:-/var/local/usb-ssh/wifi}
WIFI_DISABLE=${WIFI_DISABLE:-$DIR/scripts/wifi-disable.sh}
WIFI_ENABLE=${WIFI_ENABLE:-$DIR/scripts/wifi-enable.sh}
# There while Wi-Fi is off because the Kindle went to sleep: it comes back on at the wake-up.
WIFI_SLEPT=${WIFI_SLEPT:-/tmp/power-watch-wifi-slept}
# There while the USB cable carries SSH or the drive (usb-ssh.sh hold_awake): no suspend.
SUSPEND_HOLD=${SUSPEND_HOLD:-/tmp/usb-ssh-awake}
SUSPEND_DEFER=${SUSPEND_DEFER:-300}
JOBMAN_CONFIG=/mnt/us/jobman/ssh/etc/config.toml
TICK=${TICK:-60}
ALIVE=${ALIVE:-$DIR/alive.log}
ALIVE_MIN=${ALIVE_MIN:-10}
FIFO=/tmp/power-watch.$$.fifo

# Every other power watcher (its forks too: the event reader) and the lipc-wait-event they
# leave behind, with SIGKILL. The watcher's lipc-wait-event is the only one listening to
# exactly these events (Titos' own listens to more, after readyToSuspend: not matched).
stop_others() {
	for p in /proc/[0-9]* ; do
		pid=${p#/proc/}
		[ "$pid" = $$ ] && continue
		# (Gone since the glob: the shell's own redirection error, hence the braces.)
		case "$( { tr '\0' ' ' < "$p/cmdline" ; } 2> /dev/null)" in
			# A watcher started as this one was (`sh scripts/power-watch.sh`, no argument: not
			# a `stop`) and its forks, which have the same command line.
			# lipc-wait-event rewrites its arguments: the comma between the events becomes a
			# space in its command line (seen on the Kindle).
			# (Before 2026-12-10 without readyToSuspend.)
			"sh $0 "|*"lipc-wait-event -m com.lab126.powerd goingToScreenSaver"[,\ ]"outOfScreenSaver "|\
			*"lipc-wait-event -m com.lab126.powerd goingToScreenSaver"[,\ ]"outOfScreenSaver"[,\ ]"readyToSuspend ")
				kill -9 "$pid" 2> /dev/null ;;
		esac
	done
	rm -f "$PID_FILE" /tmp/power-watch.*.fifo
}

if [ "$1" = stop ] ; then
	stop_others
	exit 0
fi
stop_others
echo $$ > "$PID_FILE"

# A value from power.conf ($1), or $2.
conf() {
	v=$(sed -n "s/^$1=\([0-9]*\).*/\1/p" "$CONF" 2> /dev/null | tail -n 1)
	echo "${v:-$2}"
}

battery() {
	b=$(lipc-get-prop com.lab126.powerd battLevel 2> /dev/null)
	case "$b" in
		''|*[!0-9]*) b=$(sed -n '1s/^[^0-9]*\([0-9]*\).*/\1/p' "$BATT_CAPACITY" 2> /dev/null) ;;
	esac
	# The fuel gauge says more than 100 when full and still charging.
	[ -n "$b" ] && [ "$b" -gt 100 ] 2> /dev/null && b=100
	echo "${b:-0}"
}

charging() {
	case "$(cat "$CHARGER_STATUS" 2> /dev/null)" in
		Charging|Full|"Not charging"|1) echo 1 ;;
		*) echo 0 ;;
	esac
}

log() {
	echo "$(date +%s) $1 $(battery) $(charging) $(date '+%Y-%m-%d %H:%M')" >> "$LOG"
	if [ "$(stat -c %s "$LOG" 2> /dev/null || echo 0)" -gt 65536 ] ; then
		tail -n 1000 "$LOG" > "$LOG.new" && mv -f "$LOG.new" "$LOG"
	fi
	# Written out now: the sleep line comes right before a suspend, and a Kindle that never wakes
	# up again is powered off hard (/var/local is ext3: no half-written log to replay).
	sync
}

# One line in alive.log ($1: alive or start), written out at once.
alive() {
	up=$(cut -d ' ' -f 1 /proc/uptime 2> /dev/null)
	echo "$(date +%s) $1 ${up%.*} $(battery) $(date '+%Y-%m-%d %H:%M:%S')" >> "$ALIVE"
	if [ "$(stat -c %s "$ALIVE" 2> /dev/null || echo 0)" -gt 32768 ] ; then
		tail -n 500 "$ALIVE" > "$ALIVE.new" && mv -f "$ALIVE.new" "$ALIVE"
	fi
	sync
}

note() {
	echo "$(date '+%Y-%m-%d %H:%M') power-watch: $*" >> "$DIR/info.log"
}

# Wi-Fi radio on (connected or looking for a network).
wifi_on() {
	# The switch itself: just turned on (a wake-up, then asleep again at once), wifid may not
	# say anything yet, and Wi-Fi then stayed on for the whole sleep.
	[ "$(lipc-get-prop com.lab126.cmd wirelessEnable 2> /dev/null)" = 1 ] && return 0
	case "$(lipc-get-prop com.lab126.wifid cmState 2> /dev/null)" in
		''|NA) return 1 ;;
	esac
	return 0
}

ssh_port() {
	p=$(sed -n 's/^PORT *= *"\{0,1\}\([0-9]*\).*/\1/p' "$JOBMAN_CONFIG" 2> /dev/null | head -n 1)
	echo "${p:-22}"
}

# An SSH session over Wi-Fi: an established connection to the SSH port on wlan0's address.
ssh_over_wifi() {
	ip=$(ifconfig wlan0 2> /dev/null | sed -n 's/.*inet addr:\([0-9.]*\).*/\1/p')
	[ -n "$ip" ] || return 1
	netstat -tn 2> /dev/null | grep ESTABLISHED | grep -q " $ip:$(ssh_port) "
}

# Why Wi-Fi must stay on now (printed), or nothing. $1 `sleep`: going to sleep, when SSH over
# Wi-Fi chosen doesn't count (only a session open does).
keep_reason() {
	if [ "$1" != sleep ] && [ -e "$SSH_WIFI" ] ; then echo "SSH over Wi-Fi chosen"
	elif ssh_over_wifi ; then echo "SSH session over Wi-Fi"
	elif pidof wifi-transfer > /dev/null 2>&1 ; then echo "Wi-Fi Transfer running"
	fi
}

# $1: why (`sleep`, `idle N min`), also given to keep_reason.
wifi_off() {
	wifi_on || return 0
	why=$(keep_reason "$1")
	if [ -n "$why" ] ; then
		note "Wi-Fi kept on ($1): $why"
		return 1
	fi
	note "Wi-Fi off ($1)"
	sh "$WIFI_DISABLE" > /dev/null 2>&1
	return 0
}

# wlan0's received + sent bytes, or nothing without wlan0.
wlan_bytes() {
	sed -n 's/^ *wlan0: *//p' "$NET_DEV" 2> /dev/null | awk '{ printf "%.0f\n", $1 + $9 }'
}

# One line per powerd event, from lipc-wait-event (through the FIFO).
events() {
	DEFERRED=0
	while read -r name rest ; do
		case "$name" in
			goingToScreenSaver)
				log sleep
				if [ "$(conf WIFI_OFF_ON_SLEEP 1)" = 1 ] && wifi_on && wifi_off sleep ; then
					: > "$WIFI_SLEPT"
				fi
				DEFERRED=0
				;;
			outOfScreenSaver)
				log wake
				# Wi-Fi was on when the Kindle went to sleep: on again now, not when something
				# first needs it (the feeds, an update check: they waited for it, 2026-12-15).
				# In the background: wifid takes a while, the events don't wait for it.
				if [ -e "$WIFI_SLEPT" ] ; then
					rm -f "$WIFI_SLEPT"
					note "Wi-Fi on (wake)"
					sh "$WIFI_ENABLE" > /dev/null 2>&1 &
				fi
				;;
			readyToSuspend)
				# powerd sends it again and again (counting down) until it suspends; once
				# deferred, again when the delay is over.
				if [ -e "$SUSPEND_HOLD" ] ; then
					lipc-set-prop -i com.lab126.powerd deferSuspend "$SUSPEND_DEFER" 2> /dev/null
					[ "$DEFERRED" = 0 ] && note "suspend deferred: the USB cable carries SSH or the drive"
					DEFERRED=1
				fi
				;;
		esac
		: "$rest"
	done
}

LWE=
READER=
start_events() {
	rm -f "$FIFO"
	mkfifo "$FIFO" || return
	events < "$FIFO" &
	READER=$!
	lipc-wait-event -m com.lab126.powerd goingToScreenSaver,outOfScreenSaver,readyToSuspend > "$FIFO" 2> /dev/null &
	LWE=$!
}

stop_events() {
	# lipc-wait-event ignores TERM.
	[ -n "$LWE" ] && kill -9 "$LWE" 2> /dev/null
	[ -n "$READER" ] && kill "$READER" 2> /dev/null
	LWE=
	READER=
	rm -f "$FIFO"
}

cleanup() {
	stop_events
	[ -n "$SLEEPER" ] && kill "$SLEEPER" 2> /dev/null
	[ "$(cat "$PID_FILE" 2> /dev/null)" = $$ ] && rm -f "$PID_FILE"
}
trap cleanup EXIT
trap 'exit 0' TERM INT HUP

start_events
alive start
IDLE=0
LAST=$(wlan_bytes)
SLEEPER=
MINUTES=0
while : ; do
	# In the background, so that TERM ends the wait at once.
	sleep "$TICK" &
	SLEEPER=$!
	wait "$SLEEPER"
	SLEEPER=
	# powerd restarted, or lipc-wait-event died: listen again.
	if [ -z "$LWE" ] || ! kill -0 "$LWE" 2> /dev/null ; then
		stop_events
		start_events
	fi
	# The event missed (lipc-wait-event restarted), or powerd not sending it again when a
	# deferSuspend runs out: defer again here, well before SUSPEND_DEFER is over.
	if [ -e "$SUSPEND_HOLD" ] && [ "$(lipc-get-prop com.lab126.powerd state 2> /dev/null)" = readyToSuspend ] ; then
		lipc-set-prop -i com.lab126.powerd deferSuspend "$SUSPEND_DEFER" 2> /dev/null
	fi
	MINUTES=$((MINUTES + 1))
	if [ "$ALIVE_MIN" -gt 0 ] && [ "$MINUTES" -ge "$ALIVE_MIN" ] ; then
		alive alive
		MINUTES=0
	fi
	NOW=$(wlan_bytes)
	LIMIT=$(conf WIFI_IDLE_MIN 15)
	# (The counters start again at 0 when wlan0 comes back: not idle then.)
	if [ "$LIMIT" -gt 0 ] && [ -n "$NOW" ] && [ -n "$LAST" ] && [ "$NOW" -ge "$LAST" ] && wifi_on && \
	   [ $((NOW - LAST)) -lt "$(conf IDLE_BYTES 16384)" ] && [ -z "$(keep_reason)" ] ; then
		IDLE=$((IDLE + 1))
		if [ "$IDLE" -ge "$LIMIT" ] ; then
			wifi_off "idle $IDLE min"
			IDLE=0
		fi
	else
		IDLE=0
	fi
	LAST=$NOW
done
