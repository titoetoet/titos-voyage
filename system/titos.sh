#! /bin/sh
# Start Titos on a jailbroken Kindle Oasis 3 (FW 5.18.2), Paperwhite 12 (MTK, FW 5.17+), Oasis 2
# (FW 5.16.2.1.1) or Voyage (FW 5.13.6).
# Installed in /var/local/titos (ext3): unlike /mnt/us, it stays mounted while the
# books are exported to the PC over USB. Only the books live on /mnt/us.
#
# Started by `;kpm launch titos` (/mnt/us/Applications/Titos/titos.sh), by /mnt/us/emergency.sh at boot,
# or over SSH. Stops the Amazon UI first (`custom-mode on`) if it's running.
#
# When Titos quits:
#   /tmp/reboot, /tmp/power_off  reboot / power off
#   /tmp/titos_userstore          /mnt/us went to the PC: wait for it, start Titos again
#   /tmp/titos_handoff.json       the hand-off (crates/ui/src/handoff.rs): run apps/<app>.sh with its
#                                arguments, then the next hand-off (one app to the next, at most
#                                $HANDOFF_MAX in a row), then Titos; one for Titos ("app": "titos",
#                                "open_path": a book) is left for Titos, which opens the book
#   /tmp/titos_app                (older Titos) run apps/$(cat /tmp/titos_app).sh, start Titos again
#   /tmp/titos_deploy             `mise run titos:deploy` stopped Titos: do nothing
#   /tmp/titos_update             Titos downloaded and checked an update: install it (the tarball's
#                                path, then its unpacked size in KB), then this script again, the
#                                new one (docs/titos/UPDATE.md §5)
#   /tmp/titos_rollback           put back the version the last update replaced (.prev)
#   (Audiobooks playing in the background is stopped first, but after a deploy)
#   a crash (exit status not 0)  start Titos again; the 3rd crash within 60 s: the rescue screen
#                                (titos-rescue: Retry, Settings, USB drive, Previous version, Amazon
#                                UI, the log); the 2nd of a new update not yet confirmed
#                                (.update-pending): the previous version (.prev), automatically
#   anything else (menu "Amazon UI")  bring the Amazon UI back (`custom-mode off`)
# The Amazon UI is always the way out: without titos-rescue, or when it fails, it comes back as
# before; so it does when /mnt/us/DISABLE_LAUNCHER appears.
# `powerd` must keep running: it handles the power button, sleep and the frontlight.

CUSTOM_MODE=/mnt/us/custom/custom-mode.sh
ESCAPE=/mnt/us/DISABLE_LAUNCHER

# custom-mode.sh is on /mnt/us, which on the Paperwhite 12 (FUSE fsp) answers "Stale file
# handle" for minutes after the Amazon UI stops: waited for (up to 5 minutes) before the way
# back to the Amazon UI, which would otherwise fail and leave the screen as it is.
custom_mode_off() {
	i=0
	while [ ! -r "$CUSTOM_MODE" ] && [ $i -lt 150 ] ; do
		sleep 2
		i=$((i + 1))
	done
	sh "$CUSTOM_MODE" off
}

# `;kpm launch titos` exports IFS, and BusyBox awk segfaults when IFS is in its environment
# (any value): the hand-off parser then failed, so Settings and every app did nothing after
# a trip to the Amazon UI (2026-12-11). Unset, it's the default for this shell and gone for
# everything started from it (power-watch.sh, usb-ssh.sh, ip.sh use awk too).
unset IFS

WORKDIR=$(dirname "$0")
cd "$WORKDIR" || exit 1

# BusyBox `pgrep -x` doesn't match `./titos`, `pidof` does.
if pidof titos > /dev/null ; then
	echo "Titos is already running."
	exit 0
fi

# While an app from the Applications menu runs, Titos itself is not running, so `pidof titos`
# misses this script's loop: a second start (;kpm launch titos, emergency.sh) then ran a
# second loop, and each app got Titos started on top of it (2026-12-05). Hence a lock.
# `mkdir` takes it in one step: of two starts at the same moment, only one gets it (a pid
# file checked, then written, let both through). It holds the loop's pid, and goes when the
# loop ends; a loop that got killed leaves it behind, and the next start takes it over.
LOCK=/tmp/titos-loop.lock
i=0
until mkdir "$LOCK" 2> /dev/null ; do
	OTHER=$(cat "$LOCK/pid" 2> /dev/null)
	if [ -n "$OTHER" ] && grep -q 'titos\.sh' "/proc/$OTHER/cmdline" 2> /dev/null ; then
		echo "Titos' loop is already running (pid $OTHER)."
		exit 0
	fi
	# No pid yet: the other start has just taken the lock, give it a moment to write it.
	# Its pid is no loop (any more): left behind.
	if [ -n "$OTHER" ] || [ $i -ge 2 ] ; then
		rm -rf "$LOCK"
	else
		sleep 1
	fi
	i=$((i + 1))
	if [ $i -ge 10 ] ; then
		echo "Can't take $LOCK."
		exit 1
	fi
done
echo $$ > "$LOCK/pid"
trap 'rm -rf "$LOCK"' EXIT

# Titos ran this boot: emergency.sh and upstart/titos.conf start it by themselves only when this
# mark is missing. They made it only when they started Titos, so a Titos started otherwise
# (;kpm launch, KUAL, a deploy, an update's restart) left none, and the Amazon UI chosen from
# its menu came back to Titos 20 s later, at framework_ready (2026-12-15). /var/tmp is tmpfs:
# gone at the next boot.
: > /var/tmp/titos-autostarted 2> /dev/null

if [ -e "$ESCAPE" ] ; then
	echo "$ESCAPE exists: not starting Titos."
	exit 0
fi

# Only on a Kindle Titos knows (scripts/kindle-model.sh, as the binary's own check): every model
# has its own EPDC ioctls, battery and boot hooks, and a guess sends the wrong ones. Checked before
# the Amazon UI is stopped, so it stays. TITOS_MODEL (in the environment or config.sh: koa2, koa3,
# pw12, kv) says which it is when its code is missing from the lists.
# shellcheck disable=SC1091
[ -z "$TITOS_MODEL" ] && [ -e config.sh ] && TITOS_MODEL=$(. ./config.sh > /dev/null 2>&1; echo "$TITOS_MODEL")
if [ -n "$TITOS_MODEL" ] ; then
	# For the binary too (its own check reads the environment).
	export TITOS_MODEL
elif [ -f scripts/kindle-model.sh ] && . scripts/kindle-model.sh && ! kindle_model "${TITOS_USID:-/proc/usid}" > /dev/null ; then
	echo "--- not starting: this Kindle ($(head -c 6 "${TITOS_USID:-/proc/usid}" 2> /dev/null)…) isn't one Titos runs on (Oasis 2, Oasis 3, Paperwhite 12, Voyage) $(date)" >> info.log
	echo "This Kindle isn't one Titos runs on."
	exit 0
fi

# An install (deploy or update) cut off while swapping the old items for the new ones (power
# lost, killed): put the old ones back, so Titos is one whole version, not half of each. Not
# while a deploy is running (it holds the lock); the lock's fd stays in the subshell.
# Titos' folder and the apps' beside it (an update installs them too).
for items in ./.deploy-items ../*/.deploy-items ; do
	[ -f "$items" ] || continue
	d=${items%/.deploy-items}
	(
		flock -n 9 || exit 0
		log=$PWD/info.log
		cd "$d" || exit 0
		ok=1
		while read -r p ; do
			[ -n "$p" ] && { [ -e ".deploy-old/$p" ] || [ -L ".deploy-old/$p" ] ; } || continue
			if rm -rf "./$p" && mv ".deploy-old/$p" "$p" ; then
				echo "--- restored $d/$p (install cut off)" >> "$log"
			else
				ok=0
				echo "--- can't restore $d/$p (install cut off)" >> "$log"
			fi
		done < .deploy-items
		# What couldn't be put back stays for the next try.
		[ $ok = 1 ] && rm -rf .deploy-items .deploy-old .deploy-new .deploy-stage
	) 9> /tmp/kindle-deploy.lock
done
rm -rf .update-stage .update-stage.titos

# An update cut off between its folders (Titos installed, an app not yet): the ones it
# installed go back too (scripts/install-update.sh), so Titos and the apps are one version.
if [ -f .update-installing ] ; then
	echo "--- update cut off: putting back the previous version $(date)" >> info.log
	if ! [ -f .prev/.items ] ; then
		# Cut off before Titos' folder was swapped: put back above, the rest untouched.
		rm -f .update-installing
		echo update-failed > /tmp/titos_update_result
	elif cp scripts/rollback.sh /tmp/titos-rollback.sh 2> /dev/null && sh /tmp/titos-rollback.sh "$PWD" >> info.log 2>&1 ; then
		rm -f .update-installing
		echo "--- update failed: still $(cat VERSION 2> /dev/null)" >> info.log
		echo update-failed > /tmp/titos_update_result
	else
		# Kept: the next start tries again.
		echo "--- update failed, not all put back: $(cat VERSION 2> /dev/null)" >> info.log
		echo update-broken > /tmp/titos_update_result
	fi
	rm -f /tmp/titos-rollback.sh
fi

# A progress bar while the Amazon UI stops and Titos starts (/mnt/us/custom/progress.sh):
# without it the Amazon UI just sits there frozen. Its last stage is a handover: Titos drawing
# over the whole screen stops it.
PROGRESS=/mnt/us/custom/progress.sh
progress() {
	[ -f "$PROGRESS" ] && sh "$PROGRESS" "$@"
}

# Stopping the framework sends TERM to the processes it spawned.
trap "" TERM
if initctl status lab126_gui 2> /dev/null | grep -q 'start/' ; then
	progress begin titos
	progress stage 0 60 6 0 titos-stop
	if ! sh "$CUSTOM_MODE" on ; then
		progress end refresh
		exit 1
	fi
	progress stage 60 98 5 1 titos-start
fi
# An ignored signal stays ignored across exec: give Titos its TERM back.
trap - TERM

# shellcheck disable=SC1091
[ -e config.sh ] && . ./config.sh

export LD_LIBRARY_PATH="libs:${LD_LIBRARY_PATH}"

# Amazon's /etc/localtime (-> /var/local/system/tz) has no POSIX footer: the system's
# date reads it, but Rust's chrono falls back to UTC. Hand it the current offset
# instead (no daylight saving rules, fine for a fixed offset like UTC+7).
if [ -z "$TZ" ] ; then
	OFFSET=$(date +%z)
	case "$OFFSET" in
		[+-][0-9][0-9][0-9][0-9])
			SIGN=-
			[ "${OFFSET%????}" = "-" ] && SIGN=+
			HOURS=${OFFSET#?}
			MINUTES=${HOURS#??}
			HOURS=${HOURS%??}
			export TZ="LOC${SIGN}${HOURS}:${MINUTES}"
			;;
	esac
fi

# Kill the lipc-wait-event children left behind when Titos crashes or gets killed
# (only orphans: their parent is now init).
kill_orphans() {
	# BusyBox pgrep has no alternation in its patterns: look at every lipc-wait-event.
	for pid in $(pidof lipc-wait-event) ; do
		[ "$(cut -d ' ' -f 4 "/proc/$pid/stat" 2> /dev/null)" = 1 ] || continue
		case "$(tr '\0' ' ' < "/proc/$pid/cmdline" 2> /dev/null)" in
			*"com.lab126.powerd goingToScreenSaver"*|*"com.lab126.volumd userstoreUnAvailable"*|*"com.lab126.wifid cmConnected"*)
				# lipc-wait-event ignores SIGTERM.
				kill -9 "$pid" 2> /dev/null ;;
		esac
	done
}

userstore_ready() {
	[ "$(lipc-get-prop com.lab126.volumd driveModeState 2> /dev/null)" = 0 ] && ls /mnt/us/documents > /dev/null 2>&1
}

# Titos (or the rescue screen) starts awake: if powerd is in its screen saver (Titos was
# restarted, by a deploy or a crash, while the Kindle slept), wake it up, or the touch screen
# stays locked (cyttsp5 "lock") under a screen that looks frozen. Also from readyToSuspend:
# with a USB cable carrying SSH or the drive, power-watch.sh keeps powerd there (deferSuspend),
# the touch screen locked, for as long as the Kindle sleeps (2026-12-10: deploys restarted Titos
# 40 min into that light sleep; wakeUp takes it back to active).
wake_powerd() {
	case "$(lipc-get-prop com.lab126.powerd state 2> /dev/null)" in
		screenSaver|readyToSuspend) lipc-set-prop com.lab126.powerd wakeUp 1 2> /dev/null ;;
	esac
	# Keep powerd from showing its screen saver while we're starting.
	lipc-set-prop -i com.lab126.powerd touchScreenSaverTimeout 1 2> /dev/null
}

# Wait until the PC gives /mnt/us back: ejected on the PC, or with the Eject button on the
# screen (`scripts/usb-ssh.sh wait`, also used by Settings).
wait_userstore() {
	sh scripts/usb-ssh.sh wait >> info.log 2>&1
}

# The hand-off (crates/ui/src/handoff.rs): {"app": "notes", "args": ["--open", "/mnt/us/a.md"]}
# or {"app": "titos", "open_path": "/mnt/us/documents/b.epub"}. No jq here: this awk reads exactly
# that (an object of strings and one array of strings) into lines "a<app>", "g<arg>"…, "o<path>",
# and fails on anything else (a number, \uXXXX, a control character: no newline in an argument).
HANDOFF=/tmp/titos_handoff.json
HANDOFF_LINES=/tmp/titos_handoff.lines
HANDOFF_MAX=5
HANDOFF_AWK='
# The hand-off file (ui::handoff) as lines: "a<app>", "g<argument>"…, "o<open_path>".
# Strings only (with \" \\ \/ escapes); anything else, or a control character: exit 1.
function fail() { bad = 1; exit 1 }
function ws() { while (pos <= n && index(" \t\r\n", substr(s, pos, 1))) pos++ }
function expect(c) { ws(); if (substr(s, pos, 1) != c) fail(); pos++ }
function str(   out, c, e) {
	expect("\"")
	out = ""
	while (pos <= n) {
		c = substr(s, pos, 1); pos++
		if (c == "\"") return out
		if (c == "\\") {
			e = substr(s, pos, 1); pos++
			if (e == "\"" || e == "\\" || e == "/") c = e
			else fail()
		} else if (c < " ") fail()
		out = out c
	}
	fail()
}
{ s = s $0 "\n" }
END {
	if (bad) exit 1
	n = length(s); pos = 1
	expect("{")
	ws()
	if (substr(s, pos, 1) == "}") fail()
	while (1) {
		key = str()
		expect(":")
		ws()
		if (key == "args") {
			expect("[")
			ws()
			if (substr(s, pos, 1) == "]") pos++
			else while (1) {
				lines = lines "g" str() "\n"
				ws(); c = substr(s, pos, 1); pos++
				if (c == "]") break
				if (c != ",") fail()
			}
		} else if (key == "app") {
			lines = lines "a" str() "\n"
		} else if (key == "open_path") {
			lines = lines "o" str() "\n"
		} else fail()
		ws(); c = substr(s, pos, 1); pos++
		if (c == "}") break
		if (c != ",") fail()
	}
	ws()
	if (pos <= n) fail()
	printf "%s", lines
}'

# The next app to run, in NEXT_APP (its arguments in HANDOFF_LINES): Titos' menu Applications or
# the app that just quit handed over to it. 1: none, Titos next (a hand-off for Titos stays for it).
next_app() {
	NEXT_APP=
	: > "$HANDOFF_LINES"
	if [ -e /tmp/titos_app ] ; then
		NEXT_APP=$(cat /tmp/titos_app)
		rm -f /tmp/titos_app
	elif [ -e "$HANDOFF" ] ; then
		if ! LC_ALL=C awk "$HANDOFF_AWK" "$HANDOFF" > "$HANDOFF_LINES" 2> /dev/null ; then
			echo "--- invalid hand-off: $(tr -d '\n' < "$HANDOFF" | cut -c 1-300)" >> info.log
			rm -f "$HANDOFF" "$HANDOFF_LINES"
			return 1
		fi
		NEXT_APP=$(sed -n 's/^a//p' "$HANDOFF_LINES" | head -n 1)
		if [ "$NEXT_APP" = titos ] ; then
			NEXT_APP=
			return 1
		fi
		rm -f "$HANDOFF"
	else
		return 1
	fi
	case "$NEXT_APP" in
		''|*[!a-z0-9_-]*)
			echo "--- invalid app name: $NEXT_APP" >> info.log
			NEXT_APP=
			return 1 ;;
	esac
	if [ ! -f "apps/$NEXT_APP.sh" ] ; then
		echo "--- no apps/$NEXT_APP.sh" >> info.log
		NEXT_APP=
		return 1
	fi
}

# Run NEXT_APP with the hand-off's arguments (apps/<app>.sh passes them to the app's launcher).
run_app() {
	set --
	while IFS= read -r line ; do
		case "$line" in
			g*) set -- "$@" "${line#g}" ;;
		esac
	done < "$HANDOFF_LINES"
	rm -f "$HANDOFF_LINES"
	echo "--- app $NEXT_APP $* $(date)" >> info.log
	sh "apps/$NEXT_APP.sh" "$@" >> info.log 2>&1
	echo "--- app exit $? $(date)" >> info.log
}

kill_orphans

# SSH over Wi-Fi again if it was on, then watch the USB cable: plugged in again, it's a drive
# (SSH over USB and an eject go off). In the background, until this loop ends.
[ -f scripts/usb-ssh.sh ] && setsid sh scripts/usb-ssh.sh boot > /dev/null 2>&1 < /dev/null &
# The power watcher (scripts/power-watch.sh), also until this loop ends.
[ -f scripts/power-watch.sh ] && setsid sh scripts/power-watch.sh > /dev/null 2>&1 < /dev/null &

# Crashes: Titos again, up to CRASH_MAX within CRASH_WINDOW seconds; then the rescue screen
# (titos-rescue), whose exit status is the choice (apps/rescue/src/app.rs, Choice::code).
CRASH_MAX=3
CRASH_WINDOW=60
CRASHES=
STALE=0
RESCUE_RETRY=10
RESCUE_SETTINGS=11
RESCUE_DRIVE=12
RESCUE_PREVIOUS=14
SETTINGS_SH=/var/local/settings/settings.sh

# The watchers started below (usb-ssh.sh watch, power-watch.sh): stopped when this loop ends,
# and before an update or a rollback starts the new titos.sh, which starts its own.
stop_watchers() {
	[ -f scripts/usb-ssh.sh ] && sh scripts/usb-ssh.sh unwatch
	# SIGKILL: a TERM may be blocked, see usb-ssh.sh.
	[ -f scripts/power-watch.sh ] && sh scripts/power-watch.sh stop
}

# This script again, the one now installed (an update or a rollback replaced it; this shell
# still reads the old one's inode). exec keeps the pid and skips the EXIT trap: hand the loop's
# lock over by hand, or the new script finds it held by "another" loop and quits.
restart_script() {
	kill_orphans
	stop_watchers
	sync
	rm -rf "$LOCK"
	trap - EXIT
	exec sh ./titos.sh
}

# What Titos shows once it starts again: "updated", "update-failed", "update-broken",
# "rolled-back VERSION".
result() {
	echo "$*" > /tmp/titos_update_result
}

# Install the update Titos downloaded and checked (/tmp/titos_update: the tarball, its unpacked
# size in KB): Titos and the apps (scripts/install-update.sh). Unpacked on /var/local itself (the
# /var tmpfs is too small for it), the old items kept in .prev. Returns only when it failed:
# Titos and the apps are still the old version, whole.
install_update() {
	{ read -r PKG ; read -r UNPACKED ; } < /tmp/titos_update
	rm -f /tmp/titos_update
	echo "--- update $PKG ($UNPACKED KB) from $(cat VERSION 2> /dev/null) $(date)" >> info.log
	# A copy: it replaces scripts/ while it runs.
	status=1
	if [ -f "$PKG" ] && cp scripts/install-update.sh /tmp/titos-install-update.sh 2> /dev/null ; then
		status=0
		sh /tmp/titos-install-update.sh "$PWD" "$PKG" "$UNPACKED" >> info.log 2>&1 || status=$?
	fi
	if [ "$status" = 0 ] ; then
		rm -f "$PKG" /tmp/titos-install-update.sh
		# The new version's own clean-up, then the hard links across the apps again (in the
		# background: the new Titos can start meanwhile).
		[ -f scripts/post-update.sh ] && sh scripts/post-update.sh "$PWD" >> info.log 2>&1
		[ -f scripts/kindle-dedupe.sh ] && setsid sh scripts/kindle-dedupe.sh > /dev/null 2>&1 < /dev/null &
		# Not confirmed until the new Titos has drawn its home screen (it removes this file).
		cp VERSION .update-pending 2> /dev/null || echo unknown > .update-pending
		echo "--- update installed: $(cat VERSION 2> /dev/null)" >> info.log
		result updated
		restart_script
	fi
	rm -f /tmp/titos-install-update.sh
	if [ "$status" = 3 ] ; then
		# Not all put back: said so, rather than "unchanged".
		echo "--- update failed, not all put back: $(cat VERSION 2> /dev/null)" >> info.log
		result update-broken
		return
	fi
	echo "--- update failed: still $(cat VERSION 2> /dev/null)" >> info.log
	result update-failed
}

# Put back the version the last update replaced. Returns only when there was none to put back.
roll_back() {
	# "VERSION BUILD COMMIT": Titos then skips that build in its daily check.
	FROM=$(cat VERSION 2> /dev/null)
	echo "--- rollback from $FROM $(date)" >> info.log
	# A copy: the script replaces scripts/ with the old one while it runs.
	cp scripts/rollback.sh /tmp/titos-rollback.sh 2> /dev/null || return 1
	if sh /tmp/titos-rollback.sh "$PWD" >> info.log 2>&1 ; then
		rm -f /tmp/titos-rollback.sh
		# shellcheck disable=SC2086 # its words, on one line
		result rolled-back $FROM
		restart_script
	fi
	rm -f /tmp/titos-rollback.sh
	return 1
}

# The rescue screen until a choice that leaves it: 0 Titos again, 1 the Amazon UI (chosen, or
# no rescue screen, or it failed: the way out of custom mode is always there).
rescue() {
	while : ; do
		[ -x ./titos-rescue ] || { echo "--- no titos-rescue" >> info.log ; return 1 ; }
		wake_powerd
		echo "--- rescue $(date)" >> info.log
		LIBC_FATAL_STDERR_=1 ./titos-rescue >> info.log 2>&1
		CHOICE=$?
		echo "--- rescue exit $CHOICE $(date)" >> info.log
		kill_orphans
		case "$CHOICE" in
			"$RESCUE_RETRY") return 0 ;;
			"$RESCUE_SETTINGS")
				if [ -f "$SETTINGS_SH" ] ; then
					sh "$SETTINGS_SH" --from-titos >> info.log 2>&1
				fi ;;
			"$RESCUE_DRIVE")
				# As Settings' Tools → USB drive. Never with the cable out: switching the
				# gadget then froze the Kindle (titos-rescue checks too).
				if [ "$(sh scripts/usb-ssh.sh cable 2> /dev/null)" = 1 ] ; then
					sh scripts/usb-ssh.sh drive >> info.log 2>&1
					# volumd takes a moment to export /mnt/us; then wait for it to come back.
					i=0
					while [ $i -lt 10 ] && userstore_ready ; do sleep 1 ; i=$((i + 1)) ; done
					userstore_ready || wait_userstore
				fi ;;
			"$RESCUE_PREVIOUS")
				# Comes back only when there was no previous version: the rescue screen again.
				roll_back ;;
			*) return 1 ;;
		esac
	done
}

# Apps run in a row by hand-offs (File Manager → Notes → …) before Titos comes back.
CHAIN=0
while : ; do
	[ -e info.log ] && [ "$(stat -c '%s' info.log)" -gt $((1<<18)) ] && mv info.log archive.log

	# /mnt/us went to the PC while an app ran (or before Titos' first start): Titos can't start
	# without it ("Stale file handle"), wait for it.
	userstore_ready || wait_userstore

	# An update to install, or the previous version to put back (from Titos, or Settings).
	[ -e /tmp/titos_update ] && install_update
	if [ -e /tmp/titos_rollback ] ; then
		rm -f /tmp/titos_rollback
		roll_back
	fi

	# An app: from Titos' menu Applications, or handed over by the app that just quit (also
	# before Titos' first start: an app started outside Titos hands over, then starts titos.sh).
	if next_app ; then
		if [ $CHAIN -lt $HANDOFF_MAX ] ; then
			CHAIN=$((CHAIN + 1))
			run_app
			sync
			continue
		fi
		echo "--- $HANDOFF_MAX apps in a row: not $NEXT_APP, Titos" >> info.log
	fi
	rm -f "$HANDOFF_LINES"
	CHAIN=0

	# Titos starts awake, with its home screen.
	wake_powerd

	# powerd's automatic brightness (flAuto) isn't saved nor restored here: Titos leaves
	# it on, and only the user turns it off (Quick Panel, or a light level set by hand).

	echo "--- start $(date)" >> info.log
	LIBC_FATAL_STDERR_=1 ./titos >> info.log 2>&1
	STATUS=$?
	echo "--- exit $STATUS $(date)" >> info.log

	kill_orphans
	sync

	# Menu Applications: the app (next_app), then Titos again. An update or a rollback: at the
	# top of the loop.
	# First: left behind (an app or an update asked for at the same moment), it turned the next
	# reboot, power off or "Amazon UI" into a restart of Titos.
	if [ -e /tmp/titos_userstore ] ; then
		rm -f /tmp/titos_userstore
		wait_userstore
		continue
	fi

	# A hand-off still there after a crash is the one Titos was to take when it started (a book
	# to open): it died before that, and would again and again, never counted as a crash.
	[ "$STATUS" != 0 ] && rm -f "$HANDOFF"

	if [ -e /tmp/titos_app ] || [ -e "$HANDOFF" ] || [ -e /tmp/titos_update ] || [ -e /tmp/titos_rollback ] ; then
		continue
	fi

	# Quit on purpose: menu "Amazon UI" (status 0), reboot, power off, a deploy.
	if [ "$STATUS" = 0 ] || [ -e /tmp/reboot ] || [ -e /tmp/power_off ] || [ -e /tmp/titos_deploy ] ; then
		break
	fi

	# Paperwhite 12: /mnt/us is a FUSE file system (fsp) that answers "Stale file handle" for a
	# while after the Amazon UI stops, or just after boot (4 minutes on 2026-12-12: Titos
	# couldn't open its library, three times, and the rescue screen came). Not a crash: wait for
	# it, for 5 minutes at most, then it counts as one.
	if tail -n 4 info.log | grep -q 'Stale file handle' ; then
		STALE=$((STALE + 1))
		if [ "$STALE" -le 60 ] ; then
			echo "--- /mnt/us stale ($STALE): waiting" >> info.log
			sleep 5
			continue
		fi
	else
		STALE=0
	fi

	# A crash (an error, a panic, a signal). The escape file still gets the Amazon UI back.
	[ -e "$ESCAPE" ] && break
	NOW=$(date +%s)
	RECENT=$NOW
	for t in $CRASHES ; do
		[ $((NOW - t)) -lt $CRASH_WINDOW ] && RECENT="$RECENT $t"
	done
	CRASHES=$RECENT
	# shellcheck disable=SC2086
	set -- $CRASHES
	# A new update that never got to its home screen, crashing again: the version before it.
	if [ -f .update-pending ] && [ $# -ge 2 ] && [ -f .prev/.items ] ; then
		echo "--- crash $# within ${CRASH_WINDOW} s of a new update: the previous version" >> info.log
		roll_back
	fi
	if [ $# -lt $CRASH_MAX ] ; then
		echo "--- crash $# within ${CRASH_WINDOW} s: Titos again" >> info.log
		sleep 1
		continue
	fi
	echo "--- crash $# within ${CRASH_WINDOW} s: rescue screen" >> info.log
	if rescue ; then
		CRASHES=
		continue
	fi
	break
done

# Audiobooks playing in the background (it outlives Titos, see its audiobooks.sh): saved
# and stopped before a reboot, a power off or the Amazon UI (not after a deploy).
stop_background_audio() {
	pidof audiobooks > /dev/null || return
	# shellcheck disable=SC2046
	kill $(pidof audiobooks)
	i=0
	while [ $i -lt 10 ] && pidof audiobooks > /dev/null ; do sleep 1 ; i=$((i + 1)) ; done
}

[ -e /tmp/titos_deploy ] || stop_background_audio

# The cable watcher (`usb-ssh.sh watch`) and the power watcher: the Amazon UI has its own ways,
# and a deploy starts new ones with the new scripts.
stop_watchers

if [ -e /tmp/reboot ] ; then
	rm -f /tmp/reboot
	reboot
elif [ -e /tmp/power_off ] ; then
	rm -f /tmp/power_off
	lipc-set-prop com.lab126.powerd powerOffDevice 1 2> /dev/null || poweroff
elif [ -e /tmp/titos_deploy ] ; then
	rm -f /tmp/titos_deploy
else
	custom_mode_off
fi
