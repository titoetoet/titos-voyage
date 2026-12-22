#! /bin/sh
# What the USB cable does: one of three things while it's in, nothing while it's out.
#   drive     USB drive mode (Mass Storage): the computer has /mnt/us. Always so when the cable
#             goes in (volumd's default: useUsbForNetwork 0, disableMounting 0).
#   SSH       USB networking: SSH over USB (Jobman's dropbear on 192.168.15.244).
#   charging  neither: volumd's disableMounting unloads the gadget and keeps /mnt/us here.
# The cable back in after being out (`watch` sees it): a drive again, whatever it was before.
# Nothing is switched while it's out: switching the gadget then froze the Kindle (2026-12-06,
# twice: `ifconfig usb0 down` and useUsbForNetwork 0 three seconds after the cable came out, then
# nothing until it rebooted by itself). Out, `status` says no SSH over USB anyway.
# SSH over Wi-Fi is apart from all this, but for one thing: the cable pulled out closes it too
# (`watch`); it may be turned on again with the cable out.
#
#   usb-ssh.sh on      SSH over USB, from the drive or charging. Needs the cable.
#   usb-ssh.sh off     SSH over USB off: charging.
#   usb-ssh.sh status  prints 1 (SSH over USB: the cable in and USB networking on) or 0.
#   usb-ssh.sh drive   Tools → USB Drive: the drive to the computer, from SSH or charging.
#   usb-ssh.sh eject   the drive back from the computer (the Eject button): charging.
#   usb-ssh.sh cable   prints 1 while the cable is in, else 0.
#   usb-ssh.sh drive-status
#                      prints 1 when `drive` has something to do: the cable is in and the drive
#                      isn't exported (SSH or charging).
#   usb-ssh.sh boot    at titos.sh's start: SSH over Wi-Fi again if it was on, and `watch`.
#   usb-ssh.sh watch   one at a time, started by `boot`, stopped by titos.sh: the cable plugged in
#                      again (also after being pulled out while asleep) turns SSH over USB and an
#                      eject off, so that it's a drive; pulled out, SSH over Wi-Fi goes off
#                      (SSH over USB is off by then). While the cable carries SSH or the drive,
#                      the Kindle sleeps lightly only: screen saver, never suspend (`hold_awake`).
#   usb-ssh.sh restart-sshd
#                      our dropbear started again (the open SSH sessions stay).
#   usb-ssh.sh unwatch every watcher stopped (titos.sh, Titos stopping for good); the Kindle may
#                      sleep by itself again.
#   usb-ssh.sh wifi on|off|status
#                      SSH over Wi-Fi too: opens the port on wlan0 (the firewall drops it) and
#                      makes dropbear key-only (no password, not even Jobman's PASSWORD), since
#                      anyone on the Wi-Fi can reach it. Kept across reboots, applied by `boot`.
#   usb-ssh.sh wait    while the drive is exported (Titos and Settings quit): say so on the screen
#                      and wait for /mnt/us to come back, ejected on the computer or with the
#                      Eject button on the screen.
# The same steps as Jobman's "Enable/Disable USB SSH" (KindleTweaks/jobman, src/main.rs), but the
# UDC on the Oasis 3 is ci_hdrc.0 (state "1" while attached), not the `*.usb` Jobman looks for.
# Switching to drive mode with the cable in: volumd exports /mnt/us, Titos saves, quits and
# `titos.sh` starts it again once the drive is ejected on the computer.

JOBMAN=/mnt/us/jobman
CONFIG=$JOBMAN/ssh/etc/config.toml
# Kept across reboots (/var/local is ext3), unlike /var/tmp.
LOG=${USB_SSH_LOG:-/var/local/titos/usb-ssh.log}

# The log kept small, as power-watch.sh keeps battery.log (/var/local is 232 MB, and a cable
# that flickers or a silent USB network writes a line every few seconds): over 64 KB, its last
# 32 KB, from a whole line on. At each start of this script but the ones Titos asks every few
# seconds (status, cable, drive-status, wifi status), and by `watch` about once an hour.
cap_log() {
	[ "$(stat -c %s "$LOG" 2> /dev/null || echo 0)" -gt 65536 ] || return 0
	tail -c 32768 "$LOG" 2> /dev/null | sed 1d > "$LOG.new" && mv -f "$LOG.new" "$LOG"
}
case "$1 $2" in
	"status "*|"cable "*|"drive-status "*|"wifi status") ;;
	*) cap_log ;;
esac

# The cable is in: the charger sees it, or (without that file) a UDC is attached (`configured`,
# or `1` on this kernel).
#
# The charger (VBUS, seen by the PMIC) first: an eject (disableMounting) unloads the gadget, and
# the UDC then reads as detached with the cable still in (2026-12-06: eject-watch took that for
# the cable pulled out, a second after the eject, and put the drive back on the computer).
# `pluggedin`, not `online`: `online` means charging, and goes 0 once the battery is full (the
# same day, 4 minutes after an eject: the drive went back to the computer).
#
# Not `pluggedin` alone: on 2026-12-08 `watch` saw it 0 nine times in 7 minutes (once for 50 s)
# while the cable stayed in (the kernel turned VBUS on once and off once, powerd saw one plug
# and one unplug), and each "plug" after it undid an eject: the drive went back to the computer
# four times, and Tools hid SSH USB and USB Drive meanwhile. Read 1 a few hundred times in a row
# from another shell, so the cause is unknown. In if any of the charger's `pluggedin`, `present`
# or `online` says 1 (the three go 1 and 0 together on a real plug and unplug, measured the same
# day); `watch` also wants it out twice in a row. Each read goes to $CABLE_SEEN for the log.
# The Voyage's charger is a MAX77696, without `pluggedin`: `present` only, `online` stays 1 after
# the cable comes out (sampled every 0.5 s, FW 5.13.6, 2026-12-21: `present` 1 → 0 → 1 with the
# cable, as max77696-uic/present and wario_charger0/connected; `online` 1 all along).
CHARGER_DIR=/sys/class/power_supply/max77796-charger
CHARGER_FILES="pluggedin present online"
if [ ! -d "$CHARGER_DIR" ] && [ -d /sys/class/power_supply/max77696-charger ] ; then
	CHARGER_DIR=/sys/class/power_supply/max77696-charger
	CHARGER_FILES=present
fi
CHARGER=$CHARGER_DIR/present
cable() {
	if [ -r "$CHARGER" ] ; then
		# `read`, not `cat`: no process (`watch` asks every few seconds).
		CABLE_SEEN=
		for f in $CHARGER_FILES ; do
			v=
			{ read -r v < "$CHARGER_DIR/$f" ; } 2> /dev/null
			CABLE_SEEN="$CABLE_SEEN $f=${v:-?}"
			[ "$v" = 1 ] && return 0
		done
		return 1
	fi
	for f in /sys/class/udc/*/state ; do
		case "$(cat "$f" 2> /dev/null)" in
			configured|1) return 0 ;;
		esac
	done
	return 1
}

# /mnt/us can't go to the computer: a file on it is mounted as a loop device (the Voyage keeps
# Titos in /mnt/us/titos-voyage/titos.ext3, its /var/local being too small). volumd unmounts the
# userstore lazily for the drive mode, so the Kindle would go on writing to the FAT the computer
# has mounted (2026-12-21, Voyage: 70 s of it). Loop devices on /dev (the userstore's own) or on
# the rootfs (Amazon's .sqsh) don't count.
pinned() {
	for f in /sys/block/loop*/loop/backing_file ; do
		b=$(cat "$f" 2> /dev/null) || continue
		case "$b" in
			''|/dev/*) continue ;;
			/mnt/us/*|/mnt/base-us/*) ;;
			# Seen from a userstore mounted again after a drive mode: relative to it.
			*) [ -e "/mnt/base-us$b" ] || continue ;;
		esac
		n=${f#/sys/block/loop}
		n=${n%%/*}
		grep -q -E "^/dev/(loop/$n|loop$n) " /proc/mounts && { PINNED=$b ; return 0 ; }
	done
	return 1
}

# A value from Jobman's config.toml: `KEY = "value" # comment` or `KEY = 22`.
config() {
	sed -n "s/^$1 *= *\"\{0,1\}\([^\"#]*\)\"\{0,1\}.*/\1/p" "$CONFIG" 2> /dev/null | sed 's/ *$//' | head -n 1
}

# Replug the gadget so volumd picks the new mode, as Jobman does.
replug() {
	stay_awake
	lipc-send-event -r 3 -d 2 com.lab126.hal usbUnconfigured
	lipc-send-event -r 3 -d 2 com.lab126.hal usbPlugOut
}

# The fake usbPlugOut tells powerd the cable is gone: it may then sleep (suspend) while the
# gadget is half switched, and the Kindle never wakes from that (2026-12-05: the kernel's last
# words were "PM: Entering mem sleep", then a frozen screen until a 40 s power button hold).
# Keep it awake until the new mode is up, or 90 s, and keep the kernel log on /var/local while
# it lasts, so that a freeze leaves a trace.
DMESG_LOG=/var/local/titos/usb-ssh-dmesg.log
stay_awake() {
	lipc-set-prop -i com.lab126.powerd preventScreenSaver 1 2> /dev/null
	echo "$(date) replug: awake, powerd $(lipc-get-prop com.lab126.powerd state 2> /dev/null)" >> "$LOG"
	sync
	setsid sh -c '
		i=0
		while [ $i -lt 45 ] ; do
			dmesg | tail -n 80 > "$1.new" && mv -f "$1.new" "$1"
			sync
			sleep 2
			i=$((i + 1))
			# Drive mode began (volumd exports /mnt/us) or USB networking is up again.
			[ $i -ge 5 ] || continue
			[ "$(lipc-get-prop com.lab126.volumd driveModeState 2> /dev/null)" != 0 ] && break
			[ "$(lipc-get-prop com.lab126.volumd useUsbForNetwork 2> /dev/null)" = 1 ] && \
				ifconfig usb0 2> /dev/null | grep -q "inet addr" && break
		done
		lipc-set-prop -i com.lab126.powerd preventScreenSaver 0 2> /dev/null
		echo "$(date) replug: done after $((i * 2)) s, may sleep again" >> "$2"
		sync
	' stay_awake "$DMESG_LOG" "$LOG" > /dev/null 2>&1 < /dev/null &
}

# The cable carrying SSH or the drive (left plugged in for hours): the Kindle sleeps lightly only.
# powerd's screen saver may come (after screenSaverTimeout, or with the power button): Titos draws
# its sleep screen, the frontlight goes off, power-watch.sh turns Wi-Fi off. But never a suspend,
# which cuts the USB gadget: the SSH sessions, or the drive the computer has mounted (a FAT left
# half written). While $AWAKE is there, power-watch.sh answers powerd's readyToSuspend with
# deferSuspend. Measured 2026-12-10 with SSH over USB: screenSaver, readyToSuspend ~100 s later
# (the cable in or not), deferSuspend kept it there, SSH over USB stayed up.
# `watch` sets it while that lasts, and takes it away when the cable comes out, the cable only
# charges, or `watch` is stopped (titos.sh's end): then the Kindle suspends as usual.
# Before 2026-12-10 this held preventScreenSaver 1: no screen saver at all, and powerd ignored the
# power button ("Prevent screen saver set. Ignoring power button").
AWAKE=/tmp/usb-ssh-awake
hold_awake() {
	if [ "$1" = 1 ] ; then
		[ -e "$AWAKE" ] && return
		touch "$AWAKE"
		echo "$(date) the cable carries $2: screen saver allowed, no suspend" >> "$LOG"
	else
		[ -e "$AWAKE" ] || return
		rm -f "$AWAKE"
		echo "$(date) may suspend again" >> "$LOG"
	fi
}

# The cable pulled out can freeze the whole Kindle (2026-12-05 23:50: the kernel's last words were
# "state=0", "turn off VBUS", "USB charger is removed", then nothing, not even the power button,
# until it was held for 40 s). Two threads then put the USB controller (ci_hdrc.0) to sleep at once
# (read from the kernel's code, /dev/mem): chipidea's otg work sees VBUS go, disconnects the gadget
# ("state=0") and lets runtime PM suspend the controller, which gates its clocks; the charger's
# work (max77696_uic_psy_work, "turn off VBUS") calls Amazon's ci_suspend() through
# ci_hdrc_set_phy_vcc(), which takes no lock and writes the controller's registers: a register
# written with its clock gated hangs the i.MX bus. The cable pulled without that ("state=8", the
# bus suspended first) left the otg work out and never froze. With runtime PM off for the
# controller, only Amazon's ci_suspend() puts it to sleep (it still does, on every unplug).
# Kept until the next reboot; `boot` sets it again.
USB_DEV=/sys/devices/platform/soc/30800000.aips-bus/30b10000.usb
usb_runtime_pm_off() {
	for f in "$USB_DEV/power/control" "$USB_DEV/ci_hdrc.0/power/control" ; do
		[ -w "$f" ] && [ "$(cat "$f")" != on ] && echo on > "$f" && echo "$(date) runtime PM off: $f" >> "$LOG"
	done
}

userstore_ready() {
	[ "$(lipc-get-prop com.lab126.volumd driveModeState 2> /dev/null)" = 0 ] && ls /mnt/us/documents > /dev/null 2>&1
}

# volumd's disableMounting: 1 while the drive is ejected from the Kindle's side. Setting it to 1
# unloads the Mass Storage gadget, stops the drive mode and mounts /mnt/us; back to 0 loads the
# gadget again, which starts the drive mode with the cable in (volumd's own log lines, strings
# of /usr/sbin/volumd). volumd refuses to act on it while USB networking is on.
ejected() {
	[ "$(lipc-get-prop com.lab126.volumd disableMounting 2> /dev/null)" = 1 ]
}

set_ejected() {
	lipc-set-prop -i com.lab126.volumd disableMounting "$1" 2>> "$LOG"
	echo "$(date) disableMounting $1 (now $(lipc-get-prop com.lab126.volumd disableMounting 2> /dev/null))" >> "$LOG"
}

# Wait up to $1 seconds for /mnt/us (Jobman lives there), mounting it again if volumd
# leaves it stale after drive mode (as titos.sh did).
wait_mnt_us() {
	i=0
	while [ ! -x "$JOBMAN/bin/dropbearmulti" ] && [ $i -lt "$1" ] ; do
		if [ "$(lipc-get-prop com.lab126.volumd driveModeState 2> /dev/null)" = 0 ] && \
		   ! grep -q '^g_mass_storage' /proc/modules && [ ! -d /mnt/base-us/documents ] ; then
			/usr/sbin/mntus mount > /dev/null 2>&1
		fi
		sleep 1
		i=$((i + 1))
	done
}

# Our copy of Jobman's dropbear, on /var/local (ext3): it lives through drive mode. Jobman's
# host keys are read when it starts, its authorized_keys at each login (both on /mnt/us).
DB_DIR=/var/local/usb-ssh
DB=$DB_DIR/dropbearmulti
# Left by older versions, when SSH over USB came back after a reboot: removed.
CHOICE=$DB_DIR/ssh
# The running `watch`.
WATCH_PID=/tmp/usb-ssh-watch.pid
# Our dropbear's keepalive, in seconds (start_ours).
KEEPALIVE=15
# Our dropbear's listening daemon (dropbear -P), the one start_ours replaces.
DB_PIDFILE=/tmp/usb-ssh-dropbear.pid

# Every `watch` but this shell, with SIGKILL. A shell started from an SSH session (a deploy,
# titos.sh started again by hand) inherits SIGHUP, SIGINT and SIGTERM blocked (SigBlk 4003 from
# Jobman's dropbear): titos.sh's kill never reached such a watcher, a new one started at each
# Titos start, and on 2026-12-06 fifteen of them switched the USB at the same plug, undoing each
# other's drive mode. Killed, a watcher keeps no state but $AWAKE, which the next one (or
# `unwatch`) sets right.
stop_watchers() {
	for p in /proc/[0-9]* ; do
		pid=${p#/proc/}
		[ "$pid" = $$ ] && continue
		case "$(tr '\0' ' ' < "$p/cmdline" 2> /dev/null)" in
			*"usb-ssh.sh watch"*)
				kill -9 "$pid" 2> /dev/null && echo "$(date) stopped the watcher $pid" >> "$LOG" ;;
		esac
	done
	rm -f "$WATCH_PID"
}
# There while SSH over Wi-Fi is the choice (key-only, port open on wlan0).
WIFI=$DB_DIR/wifi

port() {
	PORT=$(config PORT)
	echo "${PORT:-22}"
}

# How many sockets listen on the SSH port.
listening() {
	netstat -tln 2> /dev/null | grep -c ":$(port) "
}

# Our dropbear daemon is running and something listens on the port.
# The daemon is the pid file's: the sessions it forked have the same command line, and parent
# init too once an older daemon is gone. One started by an older script (no -K or -P) isn't ours.
ours_listening() {
	pid=
	read -r pid < "$DB_PIDFILE" 2> /dev/null
	[ -n "$pid" ] || return 1
	case "$(tr '\0' ' ' < "/proc/$pid/cmdline" 2> /dev/null)" in
		"$DB dropbear "*"-K $KEEPALIVE -P $DB_PIDFILE "*) [ "$(listening)" -gt 0 ] ;;
		*) return 1 ;;
	esac
}

# Replace the listening dropbear (Jobman's from /mnt/us, or ours gone wrong) with ours: no
# `-l usb0`, which binds to the usb0 of the time when a replug makes a new one. On every
# interface, but Wi-Fi stays closed by the firewall (INPUT DROP; Jobman's "Enable Wi-Fi SSH"
# opens it).
# Only our daemon goes (its pid file), not the sessions it forked: those live on with the new
# one listening. Until 2026-12-09 every dropbearmulti was killed, sessions too, so that turning
# SSH over Wi-Fi on or off (key-only or not: a new daemon) cut the SSH over USB and the deploy in
# it. Jobman's, and ours without a pid file (started by an older script), still all go.
start_ours() {
	wait_mnt_us "${USB_SSH_MNT_WAIT:-40}"
	if [ ! -x "$JOBMAN/bin/dropbearmulti" ] ; then
		echo "$(date) $JOBMAN/bin/dropbearmulti missing: /mnt/us not back?" >> "$LOG"
		return 1
	fi
	mkdir -p "$DB_DIR"
	cmp -s "$JOBMAN/bin/dropbearmulti" "$DB" || cp -f "$JOBMAN/bin/dropbearmulti" "$DB"
	chmod 755 "$DB"
	OURS=
	read -r OURS < "$DB_PIDFILE" 2> /dev/null
	for pid in $(pidof dropbearmulti) ; do
		case "$(tr '\0' ' ' < "/proc/$pid/cmdline" 2> /dev/null)" in
			"$DB dropbear "*"-P $DB_PIDFILE "*) [ "$pid" = "$OURS" ] && kill -9 "$pid" 2> /dev/null ;;
			*) kill -9 "$pid" 2> /dev/null ;;
		esac
	done
	sleep 1
	PASSWORD=$(config PASSWORD)
	# -K: a keepalive every 15 s, and the session closed after 3 unanswered. Without it a session
	# whose computer went away (the cable pulled out, the USB network stalled) stayed ESTABLISHED
	# for days: the status bar kept its SSH icon (ssh_connected) and the PC's ssh hung.
	set -- -R -H/mnt/us -p"$(port)" -K "$KEEPALIVE" -P "$DB_PIDFILE"
	if [ -e "$WIFI" ] || [ "$(config ALLOW_PASSWORD_LOGIN)" = false ] ; then
		# Key-only: -s turns off password logins, Jobman's -Y master password with them.
		set -- "$@" -s
	elif [ -n "$PASSWORD" ] ; then
		set -- "$@" -Y"$PASSWORD"
	fi
	setsid "$DB" dropbear "$@" > /dev/null 2>&1 < /dev/null &
	sleep 2
	echo "$(date) our dropbear started, listening $(listening)" >> "$LOG"
}

# The firewall rule that lets SSH in over Wi-Fi (the same one Jobman's "Enable Wi-Fi SSH" adds).
wifi_rule() {
	iptables "$1" INPUT -i wlan0 -p tcp --dport "$(port)" -j ACCEPT 2> /dev/null
}

# Our dropbear runs key-only (-s), as Wi-Fi needs.
# The listening daemon's (its pid file): a session left from an older daemon has parent init too.
key_only() {
	pid=
	read -r pid < "$DB_PIDFILE" 2> /dev/null
	[ -n "$pid" ] && tr '\0' '\n' < "/proc/$pid/cmdline" 2> /dev/null | grep -qx -- -s
}

say() {
	command -v eips > /dev/null 2>&1 || return
	eips -c > /dev/null 2>&1
	row=3
	for line in "$@" ; do
		eips 2 "$row" "$line" > /dev/null 2>&1
		row=$((row + 2))
	done
}

# The touch screen. Its raw coordinates are the screen's when the Kindle is held upright (fb0's
# rotate UPRIGHT: 0, 3 on the Voyage); the other rotations mirror and swap them as Titos does
# (device.rs, should_mirror_axes and to_canonical: Titos writes its rotation to fb0 as is).
# cyttsp5_mt: event8 on the Oasis 3, event9 on the Oasis 2 (event8 is its accelerometer there).
TOUCH_EVENT=$(awk '/^N: Name="cyttsp5_mt"/ { t = 1 } t && /^H: Handlers=/ { for (i = 2; i <= NF; i++) if ($i ~ /^event/) { print $i; exit } }' \
	/proc/bus/input/devices 2> /dev/null)
TOUCH_DEV=/dev/input/${TOUCH_EVENT:-event8}
FB_ROTATE=/sys/class/graphics/fb0/rotate
# The panel, in portrait: the Oasis'. The Voyage's is smaller (1072×1448, its touch screen event1 as
# KOReader has it): no pictures there (tools/drive-mode-screens.py draws them for the Oasis), the
# words and the button, placed for its screen.
PANEL_W=1264
PANEL_H=1680
UPRIGHT=0
VOYAGE=
# shellcheck disable=SC1091
if [ -f "$(dirname "$0")/kindle-model.sh" ] && . "$(dirname "$0")/kindle-model.sh" && [ "$(kindle_model)" = kv ] ; then
	VOYAGE=1
	# Its panel is landscape: upright is rotate 3 (device.rs, startup_rotation; FW 5.13.6).
	UPRIGHT=3
	PANEL_W=1072
	PANEL_H=1448
	[ -n "$TOUCH_EVENT" ] || TOUCH_DEV=/dev/input/event1
fi

# The drive mode screens and the button's place on them: tools/drive-mode-screens.py.
SCREENS=$(dirname "$0")/usb-drive

# The way the Kindle is held now (eips draws in that orientation), the screen for it and its
# Eject button, in screen pixels: EJECT (x y width height).
# ROT: the rotation from upright (0 portrait, 1 and 3 landscape, 2 upside down), whatever the model.
layout() {
	ROT=$(cat "$FB_ROTATE" 2> /dev/null)
	ROT=$(((4 + ${ROT:-$UPRIGHT} - UPRIGHT) % 4))
	case "$ROT" in
		1|3) ORIENT=landscape ; SCR_W=$PANEL_H ;;
		*) ORIENT=portrait ; SCR_W=$PANEL_W ;;
	esac
	BTN_EJECT_PORTRAIT='222 1250 820 170'
	BTN_EJECT_LANDSCAPE='800 790 700 160'
	if [ -n "$VOYAGE" ] ; then
		BTN_EJECT_PORTRAIT='126 1150 820 170'
		BTN_EJECT_LANDSCAPE='374 790 700 160'
	else
		# shellcheck disable=SC1091
		[ -f "$SCREENS/layout.sh" ] && . "$SCREENS/layout.sh"
	fi
	if [ "$ORIENT" = landscape ] ; then EJECT=$BTN_EJECT_LANDSCAPE ; else EJECT=$BTN_EJECT_PORTRAIT ; fi
}

# A framed button ($1: x y width height) with its label ($2), drawn by eips.
eips_button() {
	# shellcheck disable=SC2086
	set -- $1 "$2"
	eips -d l=0,w="$3",h="$4" -x "$1" -y "$2" > /dev/null 2>&1
	eips -d l=ff,w=$(($3 - 16)),h=$(($4 - 16)) -x $(($1 + 8)) -y $(($2 + 8)) > /dev/null 2>&1
	eips $(((SCR_W - 16 * ${#5}) / 32)) $((($2 + $4 / 2 - 12) / 24)) "$5" > /dev/null 2>&1
}

# The drive mode screen, with its button; `ejecting` once it's pressed.
drive_screen() {
	command -v eips > /dev/null 2>&1 || return
	layout
	IMAGE=$SCREENS/$ORIENT${1:+-$1}.png
	if [ -z "$VOYAGE" ] && [ -f "$IMAGE" ] ; then
		eips -g "$IMAGE" -f > /dev/null 2>&1
		return
	fi
	# Without the images: the words, and a frame for the button.
	if [ "$1" = ejecting ] ; then
		say "Ejecting: the Kindle takes the drive back..."
		return
	fi
	say "USB drive mode: the computer has your books." \
	    "" \
	    "Eject the Kindle on the computer to come back," \
	    "or press Eject below."
	eips_button "$EJECT" "Eject"
}

# Raw touch coordinates ($1 $2) to screen ones, in SX and SY (ROT: from upright, layout).
to_screen() {
	case "$ROT" in
		1) SX=$2 ; SY=$((PANEL_W - 1 - $1)) ;;
		2) SX=$((PANEL_W - 1 - $1)) ; SY=$((PANEL_H - 1 - $2)) ;;
		3) SX=$((PANEL_H - 1 - $2)) ; SY=$1 ;;
		*) SX=$1 ; SY=$2 ;;
	esac
}

# Raw touch coordinates ($2 $3) inside the button $1 (x y width height, screen pixels).
in_button() {
	to_screen "$2" "$3"
	# shellcheck disable=SC2086
	set -- $1 "$SX" "$SY"
	[ "$5" -ge "$1" ] && [ "$5" -lt $(($1 + $3)) ] && [ "$6" -ge "$2" ] && [ "$6" -lt $(($2 + $4)) ]
}

# Returns once a finger went down and up inside the Eject button: a touch elsewhere, or one
# that slides out of it, does nothing. Reads one event at a time from the same
# open device, so nothing is lost between two reads (16 bytes: time, type, code, value; u16 words).
wait_button() {
	layout
	exec 3< "$TOUCH_DEV" || return 1
	X=0
	Y=0
	DX=-1
	DY=-1
	PRESSED=
	while : ; do
		EV=$(dd bs=16 count=1 <&3 2> /dev/null | od -An -tu2 -w16)
		[ -n "$EV" ] || return 1
		# shellcheck disable=SC2086
		set -- $EV
		case "$5:$6" in
			3:53) X=$7 ;;
			3:54) Y=$7 ;;
			1:330)
				if [ "$7" = 1 ] ; then
					PRESSED=1
					DX=-1
				else
					[ -n "$PRESSED" ] && in_button "$EJECT" "$DX" "$DY" && in_button "$EJECT" "$X" "$Y" && return 0
					[ -n "$PRESSED" ] && echo "$(date) wait: touch $DX,$DY -> $X,$Y (raw, rotation $ROT from upright) not on the button" >> "$LOG"
					PRESSED=
				fi
				;;
			# The end of a frame: the first one after the finger went down has where it did.
			0:0) [ -n "$PRESSED" ] && [ "$DX" = -1 ] && { DX=$X ; DY=$Y ; } ;;
		esac
	done
}


# The USB gadget modules loaded, for the log.
# The computer at the other end of usb0 answers: its address from the ARP table (else the
# usual 192.168.15.201), asked with ARP, which no firewall drops.
peer_answers() {
	PEER=$(awk '$6 == "usb0" && $3 != "0x0" {print $1; exit}' /proc/net/arp 2> /dev/null)
	arping -I usb0 -c 2 -w 3 "${PEER:-192.168.15.201}" > /dev/null 2>&1
}

# USB networking that stopped carrying anything while the gadget still looks connected: the
# computer's cdc_ether said "NETDEV WATCHDOG: transmit queue 0 timed out" (2026-12-09, three
# times in an hour), Tools still said SSH USB, and only turning it off and on again in Tools
# brought it back. `watch` asks the computer every 12 s and does the same itself after 3 silent
# asks in a row (36 s): only once the link has worked since the cable went in (a charger or a
# computer without the Kindle's network configured never answers), at most every 2 minutes,
# and 3 times in a row at most until it answers again.
# `off` then `on`, not `on` alone: with USB networking on, `on`'s replug (the fake
# usbUnconfigured) is ignored by volumd ("Unable to handle usbUnconfigured event: usb net = 1",
# 2026-12-09 03:26: the computer saw no disconnect, and the link stayed dead until the cable was
# pulled). `off` unloads the gadget (disableMounting), `on` loads it again: a new USB device.
LINK_OK=0
LINK_FAILS=0
LINK_REPLUGS=0
LINK_LAST=0
check_link() {
	if peer_answers ; then
		[ "$LINK_FAILS" -ge 3 ] && echo "$(date) USB network answers again" >> "$LOG"
		LINK_OK=1
		LINK_FAILS=0
		LINK_REPLUGS=0
		return
	fi
	[ "$LINK_OK" = 1 ] || return
	LINK_FAILS=$((LINK_FAILS + 1))
	[ "$LINK_FAILS" -ge 3 ] || return
	NOW=$(date +%s)
	[ $((NOW - LINK_LAST)) -ge 120 ] && [ "$LINK_REPLUGS" -lt 3 ] || return
	echo "$(date) USB network silent for $((LINK_FAILS * 12)) s (rx $(cat /sys/class/net/usb0/statistics/rx_packets 2> /dev/null), tx $(cat /sys/class/net/usb0/statistics/tx_packets 2> /dev/null)): replug" >> "$LOG"
	sync
	LINK_LAST=$NOW
	LINK_REPLUGS=$((LINK_REPLUGS + 1))
	LINK_FAILS=0
	sh "$0" off
	sleep 2
	cable && sh "$0" on
	echo "$(date) USB network cycled: gadgets [$(gadgets)], usb0 $(ifconfig usb0 2> /dev/null | sed -n 's/.*inet addr:\([0-9.]*\).*/\1/p')" >> "$LOG"
}

gadgets() {
	sed -n 's/^\(g_[a-z_]*\) .*/\1/p' /proc/modules | tr '\n' ' '
}

# The cable is in again after being out: a drive, from SSH over USB or an eject left from before.
# With the cable in, the same steps as `drive`. Logged and synced first: should the Kindle freeze,
# the log tells whether it was before or after this.
plugged() {
	echo "$(date) plugged (${CABLE_SEEN# }): SSH over USB $(lipc-get-prop com.lab126.volumd useUsbForNetwork 2> /dev/null), ejected $(lipc-get-prop com.lab126.volumd disableMounting 2> /dev/null), gadgets [$(gadgets)]" >> "$LOG"
	sync
	# volumd handles the plug first (USB networking or the drive).
	sleep 2
	if [ "$(sh "$0" status)" = 1 ] ; then
		to_drive
	elif ejected ; then
		stay_awake
		set_ejected 0
	fi
}

# The cable to the drive (Mass Storage): volumd exports /mnt/us to the computer.
to_drive() {
	if pinned ; then
		echo "$(date) to_drive: $PINNED is mounted, no drive mode" >> "$LOG"
		echo "USB drive mode isn't possible while $PINNED is mounted" >&2
		return 1
	fi
	# Move SSH to our dropbear while /mnt/us is still here: Jobman's runs from /mnt/us and
	# gets stuck when the drive goes to the computer (still in netstat, refusing every
	# connection, deaf to kill); ours from /var/local keeps going, ready for `on`.
	ours_listening || start_ours
	# Jobman brings usb0 down and replugs only with the cable in (it says this avoids kernel
	# panics); unplugged, the next plug uses drive mode anyway.
	if cable ; then
		echo "$(date) to_drive: cable in, usb0 down" >> "$LOG"
		sync
		ifconfig usb0 down 2>> "$LOG"
		lipc-set-prop -i -- com.lab126.volumd useUsbForNetwork 0
		if ejected ; then
			# Left over (volumd may keep it while USB networking was on).
			stay_awake
			set_ejected 0
		fi
		# volumd loads the Mass Storage gadget and starts the drive mode by itself (2026-12-06
		# 20:27, the cable just plugged in: STARTING a second after useUsbForNetwork 0). A replug
		# then is a fake cable out: its usbUnconfigured stopped the drive mode it had just
		# started, and the computer got an empty drive. So a replug only if nothing started.
		i=0
		while [ "$(lipc-get-prop com.lab126.volumd driveModeState 2> /dev/null)" = 0 ] && [ $i -lt 6 ] ; do
			sleep 1
			i=$((i + 1))
		done
		if [ "$(lipc-get-prop com.lab126.volumd driveModeState 2> /dev/null)" = 0 ] ; then
			replug
			echo "$(date) to_drive: no drive mode after ${i} s, replugged" >> "$LOG"
		else
			echo "$(date) to_drive: drive mode after ${i} s" >> "$LOG"
		fi
	else
		lipc-set-prop -i -- com.lab126.volumd useUsbForNetwork 0
		ejected && set_ejected 0
	fi
}

# Paperwhite 12 (MediaTek, FW 5.20.2): the USB gadget is MTP (configfs `mtpgadget`, probed
# 2026-12-12), not the Mass Storage / USB networking gadget volumd switches on the Oasis 3, and
# its UDC is 11211000.usb. The drive and SSH over USB below aren't made for it (untried, and a
# wrong switch froze the Oasis 3): not done there. SSH over Wi-Fi works as everywhere. No
# watcher either: it would close SSH over Wi-Fi when the cable comes out.
if [ -d /sys/kernel/config/usb_gadget/mtpgadget ] ; then
	case "$1" in
		status|drive-status)
			echo 0
			exit 0
			;;
		on|off|drive|eject)
			echo "$(date) $1: not on this Kindle (MTP)" >> "$LOG"
			echo "USB drive and SSH over USB aren't available on this Kindle yet" >&2
			exit 1
			;;
		wait|watch)
			exit 0
			;;
		boot)
			[ -e "$WIFI" ] && { echo "$(date) boot: SSH over Wi-Fi was chosen" >> "$LOG"; sh "$0" wifi on ; }
			exit 0
			;;
	esac
fi

case "$1" in
	status)
		cable && [ "$(lipc-get-prop com.lab126.volumd useUsbForNetwork 2> /dev/null)" = 1 ] && echo 1 || echo 0
		;;
	on)
		echo "$(date) on" >> "$LOG"
		if ! cable ; then
			echo "$(date) on: no cable" >> "$LOG"
			exit 1
		fi
		usb_runtime_pm_off
		rm -f "$CHOICE"
		lipc-set-prop -i -- com.lab126.volumd useUsbForNetwork 1
		# Charging: USB networking first, so that loading the gadget again doesn't start the
		# drive mode on its way to SSH.
		ejected && set_ejected 0
		replug
		# usb0 comes back a moment after the replug, /mnt/us a few seconds later.
		i=0
		while ! ifconfig usb0 > /dev/null 2>&1 && [ $i -lt 10 ] ; do
			sleep 1
			i=$((i + 1))
		done
		# usb0 up at once: the computer sends as soon as it sees the device, and a usb0 still down
		# then (waiting for /mnt/us, up to 40 s) left its transmit queue timing out ("NETDEV
		# WATCHDOG" a few seconds after each `on`, 2026-12-09). Jobman's config, if /mnt/us is
		# there yet, else the usual address.
		IP=$(config KINDLE_IP)
		ifconfig usb0 "${IP:-192.168.15.244}" up 2>> "$LOG"
		wait_mnt_us 40
		ours_listening || start_ours
		echo "$(date) on: listening $(listening)" >> "$LOG"
		;;
	off)
		echo "$(date) off" >> "$LOG"
		rm -f "$CHOICE"
		# Our dropbear (from /var/local) for SSH over Wi-Fi: Jobman's runs from /mnt/us.
		ours_listening || start_ours
		if ! cable ; then
			# Nothing to switch while it's out (it froze the Kindle): `watch` makes it a drive at
			# the next plug.
			exit 0
		fi
		# Without disableMounting (the Voyage's volumd has none), useUsbForNetwork 0 is the drive at
		# the next plug: not while the userstore can't go.
		if pinned ; then
			echo "$(date) off: $PINNED is mounted, USB networking stays" >> "$LOG"
			exit 1
		fi
		sync
		ifconfig usb0 down 2>> "$LOG"
		lipc-set-prop -i -- com.lab126.volumd useUsbForNetwork 0
		# Charging: volumd unloads the gadget, without the drive mode in between.
		set_ejected 1
		sleep 3
		echo "$(date) off: gadgets [$(gadgets)], drive mode $(lipc-get-prop com.lab126.volumd driveModeState 2> /dev/null)" >> "$LOG"
		;;
	eject)
		echo "$(date) eject" >> "$LOG"
		if [ "$(sh "$0" status)" = 1 ] ; then
			echo "$(date) eject: the cable carries SSH, no drive to eject" >> "$LOG"
			exit 1
		fi
		set_ejected 1
		;;
	drive)
		echo "$(date) drive" >> "$LOG"
		if ! cable ; then
			echo "$(date) drive: no cable" >> "$LOG"
			exit 1
		fi
		rm -f "$CHOICE"
		if [ "$(sh "$0" status)" = 1 ] ; then
			to_drive
		elif ejected ; then
			stay_awake
			set_ejected 0
		fi
		;;
	cable)
		cable && echo 1 || echo 0
		;;
	drive-status)
		if cable && [ "$(lipc-get-prop com.lab126.volumd driveModeState 2> /dev/null)" = 0 ] && \
		   { [ "$(sh "$0" status)" = 1 ] || ejected ; } ; then
			echo 1
		else
			echo 0
		fi
		;;
	boot)
		usb_runtime_pm_off
		rm -f "$CHOICE"
		if [ -e "$WIFI" ] ; then
			echo "$(date) boot: SSH over Wi-Fi was chosen" >> "$LOG"
			# In the background of Titos' start: time to wait out a stale /mnt/us (Paperwhite 12,
			# minutes after the Amazon UI stops), where Jobman's dropbear is.
			USB_SSH_MNT_WAIT=300 sh "$0" wifi on
		fi
		exec sh "$0" watch
		;;
	watch)
		# One watcher, with this script (a deploy brings a new one): the others go.
		stop_watchers
		echo $$ > "$WATCH_PID"
		# A watcher from before 2026-12-10, killed by the deploy, left preventScreenSaver 1
		# (see hold_awake): no screen saver ever. btfd's 2 is left alone.
		if [ "$(lipc-get-prop com.lab126.powerd preventScreenSaver 2> /dev/null)" = 1 ] ; then
			lipc-set-prop -i com.lab126.powerd preventScreenSaver 0 2> /dev/null
			echo "$(date) watch: preventScreenSaver 1 left behind, set to 0" >> "$LOG"
		fi
		# Stopped by titos.sh (`unwatch`): the Kindle may sleep again.
		trap 'hold_awake 0 ; exit 0' TERM INT
		# As it is now: with the cable in, as it is (titos.sh starts again after a deploy over SSH).
		if cable ; then WAS=1 ; else WAS=0 ; fi
		# volumd is asked whether the cable carries SSH every 4th turn (12 s) only: a
		# process each time. A plug is still seen within 3 s, an unplug within 6 s.
		N=0
		# Turns in a row the cable looked out (see cable()).
		OUT=0
		# Turns since the log was last kept small (cap_log): 1200 of them, an hour.
		TURNS=0
		while : ; do
			TURNS=$((TURNS + 1))
			if [ "$TURNS" -ge 1200 ] ; then
				TURNS=0
				cap_log
			fi
			if cable ; then
				[ "$OUT" = 1 ] && [ "$WAS" = 1 ] && echo "$(date) the cable looked out once ($OUT_SEEN), still in" >> "$LOG"
				OUT=0
				if [ "$WAS" = 0 ] ; then
					plugged
					N=0
				fi
				WAS=1
				if [ "$N" = 0 ] ; then
					if [ "$(lipc-get-prop com.lab126.volumd useUsbForNetwork 2> /dev/null)" = 1 ] ; then
						hold_awake 1 SSH
						check_link
					else
						# 1 on, 2 starting; 0 off (charging only, or ejected).
						case "$(lipc-get-prop com.lab126.volumd driveModeState 2> /dev/null)" in
							1|2) hold_awake 1 drive ;;
							*) hold_awake 0 ;;
						esac
					fi
				fi
				N=$(( (N + 1) % 4 ))
			elif [ "$WAS" = 1 ] && [ "$OUT" = 0 ] ; then
				# Out once: asked again at the next turn before anything happens.
				OUT=1
				OUT_SEEN=${CABLE_SEEN# }
			else
				if [ "$WAS" = 1 ] ; then
					echo "$(date) unplugged (${CABLE_SEEN# })" >> "$LOG"
					sync
					# The cable out ends both SSHs: over USB it's off already (`status`
					# says 0, the next plug makes it a drive; nothing is switched now, it
					# froze the Kindle), over Wi-Fi it closes. Tools turns it on again.
					[ "$(sh "$0" wifi status)" = 1 ] && sh "$0" wifi off
				fi
				WAS=0
				OUT=0
				LINK_OK=0
				LINK_FAILS=0
				LINK_REPLUGS=0
				hold_awake 0
			fi
			sleep 3
		done
		;;
	restart-sshd)
		# Our dropbear started again (a deploy that changed its options). Sessions stay.
		start_ours
		;;
	unwatch)
		# titos.sh, when Titos stops for good (the Amazon UI, a reboot, a deploy).
		stop_watchers
		hold_awake 0
		;;
	wifi)
		case "$2" in
			on)
				mkdir -p "$DB_DIR" && touch "$WIFI"
				# Key-only before the port opens (a new daemon; the sessions stay).
				# Our daemon couldn't be started (/mnt/us stale too long, on the Paperwhite 12 at
				# boot): the one listening may take passwords, so the port stays closed for now
				# (the flag stays: the next start of Titos tries again).
				if { ours_listening && key_only ; } || start_ours ; then
					wifi_rule -C || wifi_rule -I
					echo "$(date) wifi on: listening $(listening)" >> "$LOG"
				else
					echo "$(date) wifi on: our dropbear not started, Wi-Fi port left closed" >> "$LOG"
				fi
				;;
			off)
				rm -f "$WIFI"
				while wifi_rule -C ; do wifi_rule -D ; done
				# Passwords again over USB, as before.
				key_only && start_ours
				echo "$(date) wifi off" >> "$LOG"
				;;
			status)
				[ -e "$WIFI" ] && wifi_rule -C && echo 1 || echo 0
				;;
			*)
				echo "usage: $0 wifi on|off|status" >&2
				exit 2
				;;
		esac
		;;
	wait)
		drive_screen
		BUTTON=
		PRESSED_FILE=/tmp/usb-ssh-button
		start_button() {
			rm -f "$PRESSED_FILE"
			if [ -e "$TOUCH_DEV" ] ; then
				{ wait_button && touch "$PRESSED_FILE" ; } > /dev/null 2>&1 &
				BUTTON=$!
			fi
		}
		start_button
		# After a button: still in drive mode this many rounds later, it didn't work: the
		# screen and its buttons again.
		RETRY=
		# `blanket` draws Amazon's "USB Drive Mode" screen over ours about a second after volumd
		# starts the drive mode: draw ours again once it has.
		REDRAW=3
		while ! userstore_ready ; do
			if [ -n "$BUTTON" ] && ! kill -0 "$BUTTON" 2> /dev/null ; then
				BUTTON=
				if [ -e "$PRESSED_FILE" ] ; then
					RETRY=8
					rm -f "$PRESSED_FILE"
					echo "$(date) wait: button, eject" >> "$LOG"
					drive_screen ejecting
					sh "$0" eject
				else
					echo "$(date) wait: can't read $TOUCH_DEV, no button" >> "$LOG"
				fi
			fi
			if [ -n "$RETRY" ] ; then
				RETRY=$((RETRY - 1))
				if [ "$RETRY" = 0 ] ; then
					RETRY=
					echo "$(date) wait: still in drive mode, the buttons again" >> "$LOG"
					drive_screen
					start_button
				fi
			fi
			if [ -n "$REDRAW" ] ; then
				REDRAW=$((REDRAW - 1))
				[ "$REDRAW" = 0 ] && { REDRAW= ; [ -n "$BUTTON" ] && drive_screen ; }
			fi
			# After drive mode, /mnt/us may stay stale (ESTALE) while /mnt/base-us is gone
			# (measured by Aristotle on a PW4). Remount it once g_mass_storage is gone.
			if [ "$(lipc-get-prop com.lab126.volumd driveModeState 2> /dev/null)" = 0 ] && \
			   ! grep -q '^g_mass_storage' /proc/modules && [ ! -d /mnt/base-us/documents ] ; then
				/usr/sbin/mntus mount > /dev/null 2>&1
			fi
			sleep 2
		done
		if [ -n "$BUTTON" ] ; then
			# The reader and the `dd` it's blocked in.
			for pid in $(pgrep -P "$BUTTON") ; do kill "$pid" 2> /dev/null ; done
			kill "$BUTTON" 2> /dev/null
		fi
		eips -c > /dev/null 2>&1
		;;
	*)
		echo "usage: $0 on|off|status|drive|eject|cable|drive-status|boot|watch|unwatch|restart-sshd|wifi|wait" >&2
		exit 2
		;;
esac
