#! /bin/sh
# Open Titos when the Kindle starts, or not (docs/titos/INSTALL.md §2). The installer turns it on,
# nothing asked, on the Oasis 2 and Oasis 3 only; on the Paperwhite 12 it is asked for: a file
# named TITOS_AUTOSTART_ON on the Kindle's drive, which titos.sh takes at its next start (and
# TITOS_AUTOSTART_OFF, on every Kindle).
#
#   sh autostart.sh on       Titos opens at boot, once a boot (~20 s after the Amazon UI is up)
#   sh autostart.sh off      it doesn't: open it from the Library ("Titos") or ;kpm launch titos
#   sh autostart.sh status   prints on or off (exit status 0 when on)
#   sh autostart.sh purge    Paperwhite 12: off, and the upstart job taken off the root file system
# Exit status 3: the root file system had to be written and wasn't, the Kindle being neither on
# its charger nor charged enough (nothing changed: ask again on the charger).
#
# Oasis 2 / Oasis 3 / Voyage: the jailbreak's kmc.conf runs /mnt/us/emergency.sh at framework_ready. That
# file may hold someone else's lines too, so Titos only owns a marked block in it, which calls
# /mnt/us/custom/titos-autostart.sh (system/emergency.sh). An emergency.sh that is Titos' own older
# version (the whole file, from `mise run kindle:install`) counts as on and is replaced.
# Paperwhite 12: /mnt/us isn't readable yet at framework_ready (docs/pw12/PORT.md §7c), so it's an
# upstart job on the root file system instead (system/upstart/titos.conf). The job is written
# there once; on and off are then only the flag file /var/local/titos/autostart, which the job
# reads at boot. The root file system is written again only when the job is missing, or is an
# older one that doesn't read the flag (always on), and by `purge`. Only on the charger or with
# the battery at $POWER_MIN % or more: the power going while / is writable is the one thing that
# must not happen. Every such write is checked:
# sync, `mntroot ro`, and / read-only again in /proc/mounts, tried again; when it stays writable,
# a line in info.log, the file rootfs-writable beside it (Settings → This Kindle → About says so) and
# exit status 1. A root file system left writable, and the Kindle then frozen or powered off hard,
# is how a Paperwhite 12 can end up never starting again (docs/pw12/PORT.md §8).
# Either way /mnt/us/DISABLE_LAUNCHER still stops it at boot.
#
# Paths can be moved for the tests (tools/test-installer.sh).
EMERGENCY=${TITOS_EMERGENCY:-/mnt/us/emergency.sh}
AUTOSTART=${TITOS_AUTOSTART:-/mnt/us/custom/titos-autostart.sh}
UPSTART=${TITOS_UPSTART:-/etc/upstart/titos.conf}
USID=${TITOS_USID:-/proc/usid}
MOUNTS=${TITOS_MOUNTS:-/proc/mounts}
# The battery and the charger (Paperwhite 12: bd71827_bat, bd71827_ac).
POWER=${TITOS_POWER:-/sys/class/power_supply}
# The battery, in %, from which the root file system may be written without the charger.
POWER_MIN=30
# Titos' folder (/var/local/titos): this script is in its scripts/.
DIR=$(cd "$(dirname "$0")/.." && pwd)
KIT=$DIR/scripts/kindle
# What the job reads (system/upstart/titos.conf names it as is, /var/local/titos/autostart).
FLAG=$DIR/autostart
JOB_FLAG=/var/local/titos/autostart
LOG=$DIR/info.log
ROOTFS_WARN=$DIR/rootfs-writable

BEGIN='# >>> titos autostart (Settings > This Kindle > Open at startup)'
END='# <<< titos autostart'
# What Titos' own older emergency.sh (the whole file) has and nothing else does.
LEGACY='titos-autostarted'

# Paperwhite 12, by its serial number (scripts/kindle-model.sh: told apart from a Voyage's serial,
# whose characters 4 to 6 can look like a Paperwhite's code). Only the Paperwhite gets the job on
# the root file system; every other Kindle, emergency.sh on /mnt/us.
# shellcheck disable=SC1091
. "$DIR/scripts/kindle-model.sh"
pw12() {
	[ "$(kindle_model "$USID")" = pw12 ]
}

has_block() {
	[ -f "$EMERGENCY" ] && grep -qF "$BEGIN" "$EMERGENCY"
}

legacy() {
	[ -f "$EMERGENCY" ] && ! has_block && grep -qF "$LEGACY" "$EMERGENCY"
}

# emergency.sh without Titos' block, to stdout.
without_block() {
	awk -v b="$BEGIN" -v e="$END" '$0 == b { skip = 1; next } $0 == e && skip { skip = 0; next } !skip' "$EMERGENCY"
}

# Replaced in one step: kmc may read it at any moment (a boot while this runs).
write_emergency() {
	cat > "$EMERGENCY.new" && mv -f "$EMERGENCY.new" "$EMERGENCY"
}

# Nothing left but a shebang and blank lines: Titos made the file, the file goes.
only_shebang() {
	! grep -qv -e '^#!' -e '^[[:space:]]*$' "$1"
}

block() {
	printf '%s\n' "$BEGIN"
	printf '[ -f %s ] && sh %s\n' "$AUTOSTART" "$AUTOSTART"
	printf '%s\n' "$END"
}

# The installed job reads the flag file (an older one starts Titos at every boot, flag or not).
job_reads_flag() {
	grep -qF "$JOB_FLAG" "$UPSTART" 2> /dev/null
}

status() {
	if pw12; then
		[ -f "$UPSTART" ] || return 1
		job_reads_flag || return 0
		[ -f "$FLAG" ]
	else
		has_block || legacy
	fi
}

on_emergency() {
	[ -f "$AUTOSTART" ] || { echo "No $AUTOSTART: Titos isn't fully installed (scripts/kindle-setup.sh)." >&2; return 1; }
	has_block && return 0
	if [ ! -f "$EMERGENCY" ] || legacy; then
		{ echo '#!/bin/sh'; block; } | write_emergency
		return
	fi
	# Someone else's file: the block goes first (after the shebang), before any `exit` of theirs.
	if head -n 1 "$EMERGENCY" | grep -q '^#!'; then
		{ head -n 1 "$EMERGENCY"; block; tail -n +2 "$EMERGENCY"; } | write_emergency
	else
		{ block; cat "$EMERGENCY"; } | write_emergency
	fi
}

off_emergency() {
	if legacy; then
		rm -f "$EMERGENCY"
		return
	fi
	has_block || return 0
	without_block | write_emergency
	only_shebang "$EMERGENCY" && rm -f "$EMERGENCY"
	return 0
}

# A line in info.log; note: on stderr too (something went wrong).
info() {
	echo "$(date '+%Y-%m-%d %H:%M:%S') autostart: $*" >> "$LOG" 2> /dev/null
}
note() {
	info "$*"
	echo "$*" >&2
}

# How / is mounted now: ro or rw (the last line for / in /proc/mounts: the real one, over rootfs).
root_mode() {
	awk '$2 == "/" { m = $4 } END { split(m, o, ","); print o[1] }' "$MOUNTS" 2> /dev/null
}

# On the charger, or the battery at $POWER_MIN % or more. A battery that can't be read counts as
# empty: no write. The charger: a node that isn't a battery (its `type` Mains, USB… or Wireless;
# Paperwhite 12: bd71827_ac, Wireless) with `online` 1. A battery's own `online` only says the
# battery is there (bd71827_bat/online), so a battery (type Battery, or "bat" in its name)
# counts by `status` Charging or Full, or by its `capacity`.
power_ok() {
	for d in "$POWER"/* ; do
		[ -d "$d" ] || continue
		type=$(cat "$d/type" 2> /dev/null)
		case "${d##*/}" in
			*bat* | *Bat* | *BAT*) type=Battery ;;
		esac
		case "$type" in
			Battery)
				case "$(cat "$d/status" 2> /dev/null)" in
					Charging | Full) return 0 ;;
				esac
				b=$(cat "$d/capacity" 2> /dev/null)
				case "$b" in
					'' | *[!0-9]*) ;;
					*) [ "$b" -ge "$POWER_MIN" ] && return 0 ;;
				esac ;;
			Mains | USB* | Wireless)
				[ "$(cat "$d/online" 2> /dev/null)" = 1 ] && return 0 ;;
		esac
	done
	return 1
}

# The root file system is read-only but for these moments. Not a Kindle (no mntroot): nothing to do.
# 3: not enough power, nothing done.
rootfs_rw() {
	command -v mntroot > /dev/null 2>&1 || return 0
	if ! power_ok ; then
		note "the root file system isn't written with the battery below $POWER_MIN % and no charger: plug the Kindle in, then ask again"
		return 3
	fi
	[ "$(root_mode)" = rw ] && note "the root file system was writable already (before Titos wrote to it)"
	mntroot rw > /dev/null 2>&1
	[ "$(root_mode)" = rw ] && return 0
	note "can't make the root file system writable (mntroot rw): nothing written"
	# Half-done (rw, but /proc/mounts unreadable): back to read-only all the same.
	rootfs_ro
	return 1
}

# Read-only again, checked: written out first (sync), then `mntroot ro` until /proc/mounts says ro.
rootfs_ro() {
	command -v mntroot > /dev/null 2>&1 || return 0
	i=0
	while [ $i -lt 5 ]; do
		sync
		mntroot ro > /dev/null 2>&1
		if [ "$(root_mode)" = ro ]; then
			rm -f "$ROOTFS_WARN"
			return 0
		fi
		i=$((i + 1))
		sleep 1
	done
	note "THE ROOT FILE SYSTEM IS STILL WRITABLE (mntroot ro failed 5 times): restart the Kindle (Settings > This Kindle > Restart)"
	date '+%Y-%m-%d %H:%M:%S' > "$ROOTFS_WARN" 2> /dev/null
	return 1
}

# Stopped (TERM, HUP, INT: the shell that started this closed, a deploy, Titos quitting) between
# `mntroot rw` and `mntroot ro`: read-only again before going, not left writable. Set before
# `mntroot rw` (a signal during it is taken once it returns); rootfs_ro does no harm when / is
# read-only still. No job in the end: no flag either (on_upstart writes it first, and its own
# clean-up doesn't run when the trap exits): left there, the next install of the job would find
# opening at startup on already, unasked.
guard_rootfs() {
	trap 'note "stopped by a signal while the root file system was writable"; rm -f "$UPSTART.new"; rootfs_ro; [ -f "$UPSTART" ] || rm -f "$FLAG"; exit 1' TERM HUP INT
}
unguard_rootfs() {
	trap - TERM HUP INT
}

# The job from the kit, in place: one rootfs write.
install_job() {
	[ -f "$KIT/titos.conf" ] || { echo "No $KIT/titos.conf." >&2; return 1; }
	guard_rootfs
	rootfs_rw || { ok=$?; unguard_rootfs; return $ok; }
	cp "$KIT/titos.conf" "$UPSTART.new" && mv -f "$UPSTART.new" "$UPSTART"
	ok=$?
	[ $ok = 0 ] || { rm -f "$UPSTART.new"; note "can't write $UPSTART"; }
	rootfs_ro || ok=1
	unguard_rootfs
	[ $ok = 0 ] && info "upstart job $UPSTART installed"
	return $ok
}

on_upstart() {
	# On /var/local, before the job: a job reading it starts Titos at the next boot.
	# (`echo`, not `:`: a redirection that fails on a special builtin ends the script.)
	{ echo on > "$FLAG"; } 2> /dev/null || { echo "Can't write $FLAG." >&2; return 1; }
	[ -f "$UPSTART" ] && job_reads_flag && return 0
	install_job && return 0
	ok=$?
	# No job: the flag says nothing, and must not turn it on by itself once there is one.
	[ -f "$UPSTART" ] || rm -f "$FLAG"
	return $ok
}

off_upstart() {
	rm -f "$FLAG"
	[ -f "$UPSTART" ] || return 0
	job_reads_flag && return 0
	# An older job, that starts Titos whatever the flag: replaced once by one that reads it.
	install_job
}

purge_upstart() {
	rm -f "$FLAG"
	[ -f "$UPSTART" ] || return 0
	guard_rootfs
	rootfs_rw || { ok=$?; unguard_rootfs; return $ok; }
	rm -f "$UPSTART"
	ok=$?
	rootfs_ro || ok=1
	unguard_rootfs
	[ $ok = 0 ] && info "upstart job $UPSTART removed"
	return $ok
}

case $1 in
	on)
		if pw12; then on_upstart; else on_emergency; fi || exit
		sync
		echo on ;;
	off)
		# Both: a block left from before is no use on the Paperwhite either.
		off_emergency || exit 1
		if pw12; then off_upstart || exit; fi
		sync
		echo off ;;
	purge)
		off_emergency || exit 1
		if pw12; then purge_upstart || exit; fi
		sync
		echo off ;;
	status)
		if status; then echo on; else echo off; exit 1; fi ;;
	*)
		echo "Usage: $0 on|off|status|purge" >&2
		exit 2 ;;
esac
