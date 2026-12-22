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
#   a crash (exit status not 0)  start Titos again; the 3rd run in a row that crashed within
#                                $CRASH_SHORT s of its start: the rescue screen (titos-rescue: Retry,
#                                Settings, USB drive, Previous version, Amazon UI, the log)
#   a new update (.update-pending, until Titos has drawn its first frame): its starts that crashed,
#                                hung (killed here after $CONFIRM_WAIT s) or were cut off (power
#                                cycled) are counted in .update-starts, across reboots; at the 2nd:
#                                the previous version (.prev), automatically
#   anything else (menu "Amazon UI")  bring the Amazon UI back (`custom-mode off`)
# The Amazon UI is always the way out: without titos-rescue, or when it fails, it comes back as
# before; so it does when /mnt/us/DISABLE_LAUNCHER appears. custom-mode.sh on /mnt/us gone or
# unreadable: the copy every release carries (scripts/kindle/). The Amazon UI still not coming:
# the Kindle restarts, which always ends in it (custom mode's state is on tmpfs).
# `powerd` must keep running: it handles the power button, sleep and the frontlight.

CUSTOM_MODE=/mnt/us/custom/custom-mode.sh
ESCAPE=/mnt/us/DISABLE_LAUNCHER

# Seconds since boot (for how long a run lasted: the clock may jump when Wi-Fi sets it).
uptime_s() {
	u=$(cut -d . -f 1 "${TITOS_UPTIME:-/proc/uptime}" 2> /dev/null)
	case "$u" in
		''|*[!0-9]*) u=$(date +%s) ;;
	esac
	echo "$u"
}

# The Amazon UI's job is started (it may still be on its way up).
amazon_ui_up() {
	initctl status lab126_gui 2> /dev/null | grep -q 'start/'
}

# custom-mode.sh on|off. The one on /mnt/us, the drive the user sees: a folder named "custom"
# they don't know gets deleted over USB, and on the Paperwhite 12 /mnt/us (FUSE fsp) answers
# "Stale file handle" for minutes after the Amazon UI stops. Not readable: the same file in
# Titos' own folder (KIT, set below), which works without /mnt/us (its state is in /var/run).
# 127: neither is there.
custom_mode() {
	for f in "$CUSTOM_MODE" "$KIT/custom-mode.sh" ; do
		if [ -r "$f" ] ; then
			sh "$f" "$@"
			return
		fi
	done
	echo "--- no custom-mode.sh, on /mnt/us or in $KIT" >> info.log
	return 127
}

# The way back to the Amazon UI, which must not fail and leave the screen as it is. An install
# older than scripts/kindle/ only has the file on /mnt/us: waited for (up to 5 minutes, the
# Paperwhite's stale /mnt/us). `off` missing, failing, or done with the Amazon UI's job not
# started: once more (custom-mode.sh's own advice, with Titos' copy this time). The Amazon UI's job still not started: restart the Kindle. Titos
# isn't opened by itself at that boot (.amazon-ui-once, read when this script starts), or the
# restart would end in Titos again.
custom_mode_off() {
	i=0
	while [ ! -r "$CUSTOM_MODE" ] && [ ! -r "$KIT/custom-mode.sh" ] && [ $i -lt "${TITOS_CUSTOM_WAIT:-150}" ] ; do
		sleep 2
		i=$((i + 1))
	done
	# Done only when the Amazon UI's job is started: `off` also says 0 when it has nothing to
	# turn back on (its list in /var/run gone), whatever is on the screen.
	custom_mode off
	status=$?
	[ $status = 0 ] && amazon_ui_up && return 0
	echo "--- custom-mode off failed ($status, the Amazon UI $(amazon_ui_up && echo up || echo not up)) $(date)" >> info.log
	if [ -r "$KIT/custom-mode.sh" ] ; then
		sh "$KIT/custom-mode.sh" off && amazon_ui_up && return 0
	fi
	# Not all its services are back, but the Amazon UI is: nothing a restart would do better.
	amazon_ui_up && return 0
	# The restart only with the mark written: without it the boot ends in Titos again (opened at
	# startup), from where the way back fails again, and so on. Not written (/var/local full or
	# read-only): no restart, said in the log; holding the power button is then the way out.
	# (`echo`, not `:`: a redirection that fails on a special builtin ends the whole script, in
	# BusyBox ash as in bash's sh.)
	if ! { echo asked > "$AMAZON_ONCE" ; } 2> /dev/null || [ ! -f "$AMAZON_ONCE" ] ; then
		echo "--- the Amazon UI isn't coming back, and $AMAZON_ONCE can't be written: not restarting the Kindle $(date)" >> info.log
		return 1
	fi
	echo "--- the Amazon UI isn't coming back: restarting the Kindle $(date)" >> info.log
	sync
	reboot
}

# `;kpm launch titos` exports IFS, and BusyBox awk segfaults when IFS is in its environment
# (any value): the hand-off parser then failed, so Settings and every app did nothing after
# a trip to the Amazon UI (2026-12-11). Unset, it's the default for this shell and gone for
# everything started from it (power-watch.sh, usb-ssh.sh, ip.sh use awk too).
unset IFS

WORKDIR=$(dirname "$0")
cd "$WORKDIR" || exit 1
# What every release carries for /mnt/us/custom (scripts/kindle-setup.sh copies it there).
KIT=$PWD/scripts/kindle
AMAZON_ONCE=$PWD/.amazon-ui-once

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
# (`echo`, not `:`: were /var/tmp not writable, `: >` would end this script here.)
{ echo > /var/tmp/titos-autostarted ; } 2> /dev/null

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

# Started by the Kindle's boot (emergency.sh's block, the upstart job: they say so), not by hand.
AUTOSTARTED=$TITOS_AUTOSTARTED
unset TITOS_AUTOSTARTED

# What opens Titos at boot on this Kindle says so when it does (TITOS_AUTOSTARTED): every such
# file that is there has the word. Not so for one installed before 2026-12-22 (the Paperwhite's
# job on the root file system, which isn't written again for that; Titos' own older
# /mnt/us/emergency.sh), nor when none can be read.
autostarter_says() {
	said=
	for f in "${TITOS_UPSTART:-/etc/upstart/titos.conf}" /mnt/us/custom/titos-autostart.sh /mnt/us/emergency.sh ; do
		grep -q 'titos\.sh' "$f" 2> /dev/null || continue
		grep -q TITOS_AUTOSTARTED "$f" 2> /dev/null || return 1
		said=1
	done
	[ -n "$said" ]
}

# The way back to the Amazon UI failed and ended in a restart (custom_mode_off): at that boot the
# Amazon UI stays, Titos isn't opened by itself. Once: the mark goes at the first start of this
# script, and only a start by the boot is turned down; opened by hand (the Library, ;kpm launch),
# Titos starts. (With Titos not opened at startup, as on a Paperwhite 12 left as installed,
# nothing takes the mark at boot: the first tap on "Titos" did nothing.) An autostarter that
# doesn't say it started this script: as before, a start within 10 minutes of the boot with the
# Amazon UI up is taken for its own, when Titos is opened at startup at all.
if [ -e "$AMAZON_ONCE" ] ; then
	rm -f "$AMAZON_ONCE"
	by_boot=
	if [ -n "$AUTOSTARTED" ] ; then
		by_boot=1
	elif ! autostarter_says && [ "$(uptime_s)" -lt 600 ] && amazon_ui_up &&
		{ [ ! -f scripts/autostart.sh ] || sh scripts/autostart.sh status > /dev/null 2>&1 ; } ; then
		by_boot=1
	fi
	if [ -n "$by_boot" ] ; then
		echo "--- the Amazon UI was asked for before the restart: Titos not opened at this boot $(date)" >> info.log
		exit 0
	fi
fi

# /mnt/us/custom is gone (deleted over USB) while /mnt/us is readable: put back from Titos' copy
# (custom-mode.sh, the power button's kaf-holder.lua, the progress screen, the boot script).
if [ ! -e "$CUSTOM_MODE" ] && [ -f scripts/kindle-setup.sh ] && [ -d "$KIT" ] && ls /mnt/us/documents > /dev/null 2>&1 ; then
	echo "--- $CUSTOM_MODE is gone: /mnt/us/custom set up again $(date)" >> info.log
	sh scripts/kindle-setup.sh "$PWD" >> info.log 2>&1
fi

# Opening at startup, asked for from the Kindle's drive: a file or folder named
# TITOS_AUTOSTART_ON (or _OFF; both: off) at its top, taken here, at the next start of Titos
# (scripts/autostart.sh). The way to turn it on on the Paperwhite 12, where the installer leaves
# it off (it writes the root file system once there, docs/pw12/PORT.md §8), and on any Kindle
# without going through Settings. The file goes once it's done, also when it failed; it stays
# only when the Kindle has to be on its charger first (exit status 3), for the next start; one
# that can't be removed is answered once (.autostart-asked). How
# it went: info.log, and "Titos - open at startup" in the Library.
AUTOSTART_NOTE="/mnt/us/documents/Titos - open at startup.txt"
autostart_asked() {
	[ -f scripts/autostart.sh ] || return 0
	for want in off on ; do
		case $want in
			on) asked=/mnt/us/TITOS_AUTOSTART_ON ;;
			*) asked=/mnt/us/TITOS_AUTOSTART_OFF ;;
		esac
		[ -e "$asked" ] || continue
		# Answered already at an earlier start, and it couldn't be taken away (a folder with
		# something in it, the drive read-only): not again at every start, each of which could
		# write the root file system on a Paperwhite 12. The same name made anew is another.
		id="$want $(stat -c %Y "$asked" 2> /dev/null)"
		[ "$(cat .autostart-asked 2> /dev/null)" = "$id" ] && return 0
		sh scripts/autostart.sh $want >> info.log 2>&1
		status=$?
		echo "--- $asked: autostart.sh $want, exit status $status $(date)" >> info.log
		case $status in
			0) said="Titos opens when the Kindle starts: $want." ;;
			3) said="Open at startup wasn't changed: plug the Kindle into its charger (or charge it to 30 %), then open Titos again." ;;
			*) said="Open at startup couldn't be turned $want (details: Settings > System > Logs). Restart the Kindle before trying again." ;;
		esac
		{ echo "$said" ; date '+%Y-%m-%d %H:%M' ; } > "$AUTOSTART_NOTE.new" 2> /dev/null && mv -f "$AUTOSTART_NOTE.new" "$AUTOSTART_NOTE"
		# A file or an empty folder, nothing else.
		[ $status = 3 ] || rm -f "$asked" 2> /dev/null || rmdir "$asked" 2> /dev/null
		# One at a time: with both, off, and "on" goes unanswered.
		[ $want = off ] && { rm -f /mnt/us/TITOS_AUTOSTART_ON 2> /dev/null || rmdir /mnt/us/TITOS_AUTOSTART_ON 2> /dev/null ; }
		if [ $status != 3 ] && [ -e "$asked" ] ; then
			echo "--- $asked can't be removed: answered once, left where it is" >> info.log
			echo "$id" > .autostart-asked
		else
			rm -f .autostart-asked
		fi
		return 0
	done
}
autostart_asked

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
	if ! custom_mode on ; then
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
	# Emptied with `true`, not `:`: a redirection that fails on a special builtin (/tmp full)
	# ends this script, here with the Amazon UI stopped and nothing on the way back to it.
	rm -f "$HANDOFF_LINES"
	{ true > "$HANDOFF_LINES" ; } 2> /dev/null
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

# Crashes: Titos again; the CRASH_MAX-th run in a row that crashed less than CRASH_SHORT seconds
# after it started: the rescue screen (titos-rescue), whose exit status is the choice
# (apps/rescue/src/app.rs, Choice::code). Runs in a row, not crashes within a minute: a Titos
# that crashed 25 s after each start was started again for ever (three of them take more than 60 s).
CRASH_MAX=3
CRASH_SHORT=120
SHORT_RUNS=0
STALE=0
# A new update, not confirmed yet (.update-pending: Titos removes it once it has drawn its first
# frame, update::confirm_started). Its starts that didn't get there are counted in .update-starts
# ("COUNT VERSION", on /var/local: a power cycle keeps it); at the UPDATE_TRIES-th, the previous
# version is put back. A start that hangs is killed, and counts: CONFIRM_WAIT seconds without a
# sign of life from Titos (it writes $STARTING between the slow steps of its start: Wi-Fi
# turned on…; update::still_starting), or CONFIRM_MAX seconds in all. Books are imported on a
# thread, after the first frame: hundreds of them copied over USB don't make the start longer.
UPDATE_TRIES=2
CONFIRM_WAIT=${TITOS_CONFIRM_WAIT:-180}
CONFIRM_MAX=${TITOS_CONFIRM_MAX:-900}
STARTING=/tmp/titos_starting
UPDATE_STARTS=.update-starts
PENDING_RUN=
STARTS=0

# The starts of the update now pending that didn't get to its first frame (0: none, or the count
# is another update's).
update_starts() {
	n=0
	if [ -f "$UPDATE_STARTS" ] && read -r n of < "$UPDATE_STARTS" ; then
		[ "$of" = "$(head -n 1 .update-pending 2> /dev/null)" ] || n=0
	fi
	case "$n" in
		''|*[!0-9]*) n=0 ;;
	esac
	echo "$n"
}

# This run wasn't a failed start of the update (Titos quit on purpose, /mnt/us was away): not
# counted.
forgive_start() {
	[ -n "$PENDING_RUN" ] && [ -f .update-pending ] && echo "$STARTS $(head -n 1 .update-pending)" > "$UPDATE_STARTS"
	PENDING_RUN=
}

# Titos, until it quits; its exit status in STATUS. A new update not confirmed yet: watched, and
# killed when it hasn't drawn its first frame and has been silent for CONFIRM_WAIT seconds, or
# has taken CONFIRM_MAX seconds (a hang: the screen would stay as it is for ever, and nothing
# would put the previous version back). Silence is counted here, in turns of this loop, from
# the last change of $STARTING's content: not from clocks, which Wi-Fi sets while Titos starts.
run_titos() {
	if [ -z "$PENDING_RUN" ] ; then
		LIBC_FATAL_STDERR_=1 ./titos >> info.log 2>&1
		STATUS=$?
		return
	fi
	rm -f "$STARTING"
	LIBC_FATAL_STDERR_=1 ./titos >> info.log 2>&1 &
	TITOS_PID=$!
	(
		i=0
		silent=0
		last=
		while [ $silent -lt "$CONFIRM_WAIT" ] && [ $i -lt "$CONFIRM_MAX" ] && [ -f .update-pending ] && kill -0 "$TITOS_PID" 2> /dev/null ; do
			sleep 1
			i=$((i + 1))
			silent=$((silent + 1))
			beat=
			[ -f "$STARTING" ] && read -r beat < "$STARTING"
			if [ "$beat" != "$last" ] ; then
				last=$beat
				silent=0
			fi
		done
		if [ -f .update-pending ] && kill -0 "$TITOS_PID" 2> /dev/null ; then
			if [ $silent -ge "$CONFIRM_WAIT" ] ; then
				echo "--- the update gave no sign of life for $CONFIRM_WAIT s before its home screen ($i s after it started): killed $(date)" >> info.log
			else
				echo "--- the update didn't draw its home screen in $CONFIRM_MAX s: killed $(date)" >> info.log
			fi
			kill -9 "$TITOS_PID" 2> /dev/null
		fi
	) > /dev/null 2>&1 &
	WATCHDOG=$!
	wait "$TITOS_PID"
	STATUS=$?
	kill "$WATCHDOG" 2> /dev/null
	wait "$WATCHDOG" 2> /dev/null
	rm -f "$STARTING"
}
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
		rm -f "$UPDATE_STARTS"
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

	# A new update not confirmed yet: this start is counted before it begins (a hang ended by a
	# power cycle never comes back here). Too many already: the previous version instead.
	PENDING_RUN=
	if [ -f .update-pending ] ; then
		STARTS=$(update_starts)
		if [ "$STARTS" -ge $UPDATE_TRIES ] && [ -f .prev/.items ] ; then
			echo "--- the update didn't start $STARTS times: the previous version" >> info.log
			# Comes back only when it couldn't: Titos as it is, then.
			roll_back
		fi
		echo "$((STARTS + 1)) $(head -n 1 .update-pending)" > "$UPDATE_STARTS"
		sync
		PENDING_RUN=1
	else
		rm -f "$UPDATE_STARTS"
	fi

	echo "--- start $(date)" >> info.log
	STARTED=$(uptime_s)
	run_titos
	RAN=$(($(uptime_s) - STARTED))
	echo "--- exit $STATUS $(date)" >> info.log
	[ -f .update-pending ] || rm -f "$UPDATE_STARTS"

	kill_orphans
	sync

	# Menu Applications: the app (next_app), then Titos again. An update or a rollback: at the
	# top of the loop.
	# First: left behind (an app or an update asked for at the same moment), it turned the next
	# reboot, power off or "Amazon UI" into a restart of Titos.
	if [ -e /tmp/titos_userstore ] ; then
		rm -f /tmp/titos_userstore
		forgive_start
		SHORT_RUNS=0
		wait_userstore
		continue
	fi

	# A hand-off still there after a crash is the one Titos was to take when it started (a book
	# to open): it died before that, and would again and again, never counted as a crash.
	[ "$STATUS" != 0 ] && rm -f "$HANDOFF"

	if [ -e /tmp/titos_app ] || [ -e "$HANDOFF" ] || [ -e /tmp/titos_update ] || [ -e /tmp/titos_rollback ] ; then
		forgive_start
		SHORT_RUNS=0
		continue
	fi

	# Quit on purpose: menu "Amazon UI" (status 0), reboot, power off, a deploy.
	if [ "$STATUS" = 0 ] || [ -e /tmp/reboot ] || [ -e /tmp/power_off ] || [ -e /tmp/titos_deploy ] ; then
		forgive_start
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
			forgive_start
			sleep 5
			continue
		fi
	else
		STALE=0
	fi

	# A crash (an error, a panic, a signal). The escape file still gets the Amazon UI back.
	[ -e "$ESCAPE" ] && break
	# A new update that never got to its home screen, failing again: the version before it.
	if [ -n "$PENDING_RUN" ] && [ -f .update-pending ] && [ $((STARTS + 1)) -ge $UPDATE_TRIES ] && [ -f .prev/.items ] ; then
		echo "--- start $((STARTS + 1)) of a new update failed: the previous version" >> info.log
		roll_back
	fi
	# A run that lasted is no crash at start: the count begins again.
	if [ "$RAN" -lt $CRASH_SHORT ] ; then
		SHORT_RUNS=$((SHORT_RUNS + 1))
	else
		SHORT_RUNS=0
	fi
	if [ $SHORT_RUNS -lt $CRASH_MAX ] ; then
		echo "--- crash after $RAN s ($SHORT_RUNS in a row within $CRASH_SHORT s of the start): Titos again" >> info.log
		sleep 1
		continue
	fi
	echo "--- crash after $RAN s ($SHORT_RUNS in a row within $CRASH_SHORT s of the start): rescue screen" >> info.log
	if rescue ; then
		SHORT_RUNS=0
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
