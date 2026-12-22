#! /bin/sh
# Host test of system/titos.sh's loop (hand-offs, crash restarts, the rescue screen), without a
# Kindle: a fake ./titos, apps and titos-rescue that follow a scenario, fake lipc-*/initctl/
# custom-mode.sh on PATH, all in a temporary folder. /tmp and /mnt/us are tmpfs of their own
# (unshare: a user and mount namespace), so the real /tmp is untouched.
#   tools/test-titos-sh.sh            all the scenarios
#   tools/test-titos-sh.sh -v         with each scenario's log
set -e
ROOT=$(cd "$(dirname "$0")/.." && pwd)
VERBOSE=
[ "$1" = -v ] && VERBOSE=1

if [ -z "$TITOS_SH_TEST_NS" ] ; then
	WORK=$(mktemp -d "${TMPDIR:-/tmp}/titos-sh-test.XXXXXX")
	trap 'rm -rf "$WORK"' EXIT
	TITOS_SH_TEST_NS=1 WORK=$WORK unshare -rm sh "$0" "$@"
	exit
fi

mount -t tmpfs none /tmp
mount -t tmpfs none /mnt
# Ours, not the host's: what setup() empties.
touch /tmp/.titos-sh-test /mnt/.titos-sh-test
FAILED=0

# One Titos folder, fakes on PATH. Each fake logs to $LOG and, at its n-th start, runs the
# scenario's step "$SCEN/<name>.<n>" (shell code) if there is one.
setup() {
	[ -e /tmp/.titos-sh-test ] && [ -e /mnt/.titos-sh-test ] || { echo "Not in the test's namespace." >&2 ; exit 1 ; }
	rm -rf "${WORK:?}/t" "$WORK/notes" "$WORK/zzz"
	find /tmp /mnt -mindepth 1 ! -name .titos-sh-test -delete
	mkdir -p "$WORK/t/apps" "$WORK/t/scripts" "$WORK/bin" "$WORK/scen" /mnt/us/custom /mnt/us/documents
	cp "$ROOT/system/titos.sh" "$WORK/t/"
	LOG=$WORK/log
	: > "$LOG"
	SCEN=$WORK/scen
	rm -f "$SCEN"/*
	export LOG SCEN
	fake() {
		cat > "$1" <<- EOF
		#! /bin/sh
		n=\$(( \$(cat "$WORK/count.$2" 2> /dev/null || echo 0) + 1 ))
		echo \$n > "$WORK/count.$2"
		echo "$2 \$*" >> "$LOG"
		[ -f "$SCEN/$2.\$n" ] && . "$SCEN/$2.\$n"
		exit 0
		EOF
		chmod +x "$1"
	}
	# custom-mode.sh: as the real one, `on` stops the Amazon UI's job and `off` starts it (the
	# fake initctl reads $WORK/gui); a scenario's step, run after that, may say otherwise.
	fake_mode() {
		cat > "$1" <<- EOF
		#! /bin/sh
		n=\$(( \$(cat "$WORK/count.$2" 2> /dev/null || echo 0) + 1 ))
		echo \$n > "$WORK/count.$2"
		echo "$2 \$*" >> "$LOG"
		case "\$1" in
			on) echo stop/waiting > "$WORK/gui" ;;
			off) echo "start/running, process 1" > "$WORK/gui" ;;
		esac
		[ -f "$SCEN/$2.\$n" ] && . "$SCEN/$2.\$n"
		exit 0
		EOF
		chmod +x "$1"
	}
	rm -f "$WORK"/count.*
	fake "$WORK/t/titos" titos
	fake "$WORK/t/titos-rescue" rescue
	fake "$WORK/t/apps/notes.sh" notes
	fake "$WORK/t/apps/files.sh" files
	fake "$WORK/t/scripts/usb-ssh.sh" usb-ssh
	fake "$WORK/t/scripts/power-watch.sh" power-watch
	fake_mode /mnt/us/custom/custom-mode.sh custom-mode
	fake "$WORK/bin/lipc-set-prop" lipc-set-prop
	fake "$WORK/bin/reboot" reboot
	# df: the real one, unless a scenario says how many KB are free in $WORK/df-free.
	cat > "$WORK/bin/df" <<- EOF
	#! /bin/sh
	if [ -f "$WORK/df-free" ] ; then
		echo "Filesystem 1024-blocks Used Available Capacity Mounted on"
		echo "fake 200000 0 \$(cat "$WORK/df-free") 0% /var/local"
	else
		exec $(command -v df) "\$@"
	fi
	EOF
	rm -f "$WORK/df-free"
	cat > "$WORK/bin/lipc-get-prop" <<- 'EOF'
	#! /bin/sh
	case "$2" in
		driveModeState) cat "$WORK/drive" 2> /dev/null || echo 0 ;;
		state) cat "$WORK/powerd" 2> /dev/null || echo active ;;
		*) echo 0 ;;
	esac
	EOF
	# The Amazon UI's job: stopped, unless a scenario says otherwise in $WORK/gui.
	cat > "$WORK/bin/initctl" <<- 'EOF'
	#! /bin/sh
	echo "lab126_gui $(cat "$WORK/gui" 2> /dev/null || echo stop/waiting)"
	EOF
	rm -f "$WORK/gui"
	# The real install, rollback and clean-up scripts; the hard-linker faked (in the background).
	cp "$ROOT/deploy/kindle-install.sh" "$ROOT/system/scripts/rollback.sh" "$ROOT/system/scripts/post-update.sh" \
		"$ROOT/system/scripts/install-update.sh" "$ROOT/system/scripts/kindle-model.sh" "$WORK/t/scripts/"
	# An Oasis 3 (titos.sh only starts on a Kindle it knows).
	echo G000WP0000000000 > "$WORK/usid"
	export TITOS_USID=$WORK/usid
	unset TITOS_MODEL
	fake "$WORK/t/scripts/kindle-dedupe.sh" dedupe
	echo "0.1.0 1 old" > "$WORK/t/VERSION"
	# An app beside Titos (/var/local/notes), as an update brings them too.
	mkdir -p "$WORK/notes"
	echo old > "$WORK/notes/notes"
	echo junk > "$WORK/notes/old-junk"
	# The settings app the rescue screen starts.
	mkdir -p /mnt/settings
	chmod +x "$WORK/bin/"*
}

step() {
	cat > "$SCEN/$1"
}

run() {
	(cd "$WORK/t" && PATH="$WORK/bin:$PATH" timeout 60 sh ./titos.sh > /dev/null 2>&1) || true
	# Keep only the fakes' lines, without the background ones (usb-ssh boot, power-watch) and
	# their stops at the loop's end, checked apart: once each, whatever the way out.
	grep -v -e '^usb-ssh boot' -e '^usb-ssh unwatch' -e '^power-watch' -e '^lipc-set-prop' -e '^dedupe' "$LOG" | sed 's/ *$//' > "$WORK/got" || true
	STOPS="$(grep -c '^usb-ssh unwatch' "$LOG" || true) $(grep -c '^power-watch stop' "$LOG" || true)"
}

expect() {
	name=$1
	printf '%s\n' "$2" > "$WORK/want"
	# An update or a rollback starts the new titos.sh: the watchers stop once more before it.
	want_stops=${STOPS_WANT:-1 1}
	STOPS_WANT=
	if [ "$STOPS" != "$want_stops" ] ; then
		echo "FAIL $name"
		echo "     the watchers stopped (usb-ssh unwatch, power-watch stop): $STOPS times, not $want_stops"
		FAILED=1
	elif cmp -s "$WORK/want" "$WORK/got" ; then
		echo "ok   $name"
	else
		echo "FAIL $name"
		diff "$WORK/want" "$WORK/got" | sed 's/^/     /'
		FAILED=1
	fi
	[ -z "$VERBOSE" ] || { sed 's/^/     | /' "$WORK/t/info.log" ; }
}

# --- powerd asleep when Titos starts (a deploy, a crash): woken up, or the touch screen stays locked

for state in active screenSaver readyToSuspend ; do
	setup
	echo $state > "$WORK/powerd"
	run
	woke=$(grep -c '^lipc-set-prop com.lab126.powerd wakeUp 1$' "$LOG" || true)
	want=1
	[ $state = active ] && want=0
	if [ "$woke" = $want ] ; then
		echo "ok   powerd $state at start: woken up $want times"
	else
		echo "FAIL powerd $state at start: woken up $woke times, not $want"
		FAILED=1
	fi
done

# --- Only on a Kindle Titos knows: another one keeps the Amazon UI, Titos isn't started

for serial in B0133H5000000000 G0033W0000000000 G000SA0000000000 ; do
	setup
	echo "$serial" > "$WORK/usid"
	run
	expect "known Kindle ($serial): Titos starts" "titos
custom-mode off"
done

for serial in B0D4000000000000 G001VD0000000000 "" ; do
	setup
	printf '%s' "$serial" > "$WORK/usid"
	printf '#! /bin/sh\necho "lab126_gui start/running"\n' > "$WORK/bin/initctl"
	(cd "$WORK/t" && PATH="$WORK/bin:$PATH" timeout 60 sh ./titos.sh > /dev/null 2>&1) || true
	if [ -s "$LOG" ] || ! grep -q "isn't one Titos runs on" "$WORK/t/info.log" ; then
		echo "FAIL unknown Kindle (${serial:-no serial}): nothing started, the Amazon UI kept"
		sed 's/^/     /' "$LOG"
		FAILED=1
	else
		echo "ok   unknown Kindle (${serial:-no serial}): nothing started, the Amazon UI kept"
	fi
done

# TITOS_MODEL in config.sh: a Kindle whose code is missing from the lists.
setup
echo B0D4000000000000 > "$WORK/usid"
echo 'TITOS_MODEL=kv' > "$WORK/t/config.sh"
step titos.1 <<- 'EOF'
	echo "model $TITOS_MODEL" >> "$LOG"
EOF
run
expect "unknown code, TITOS_MODEL=kv in config.sh: Titos starts, told the model" "titos
model kv
custom-mode off"

# --- Hand-offs

setup
step titos.1 <<- 'EOF'
	echo notes > /tmp/titos_app
EOF
run
expect "menu Applications (/tmp/titos_app)" "titos
notes
titos
custom-mode off"

setup
step titos.1 <<- 'EOF'
	printf '{"app":"files"}\n' > /tmp/titos_handoff.json
EOF
step files.1 <<- 'EOF'
	printf '%s\n' '{"app":"notes","args":["--open","/mnt/us/a b \"c\".md"]}' > /tmp/titos_handoff.json
EOF
step notes.1 <<- 'EOF'
	for a in "$@" ; do echo "arg [$a]" >> "$LOG" ; done
	printf '{"app":"titos","open_path":"/mnt/us/documents/x.epub"}' > /tmp/titos_handoff.json
EOF
step titos.2 <<- 'EOF'
	echo "handoff for titos: $(cat /tmp/titos_handoff.json)" >> "$LOG"
	rm /tmp/titos_handoff.json
EOF
run
expect "chain Titos → Files → Notes (args) → Titos (book)" "titos
files
notes --open /mnt/us/a b \"c\".md
arg [--open]
arg [/mnt/us/a b \"c\".md]
titos
handoff for titos: {\"app\":\"titos\",\"open_path\":\"/mnt/us/documents/x.epub\"}
custom-mode off"

setup
step titos.1 <<- 'EOF'
	printf '{"app":"../evil"}' > /tmp/titos_handoff.json
EOF
step titos.2 <<- 'EOF'
	printf '{"app":"notes","args":[1]}' > /tmp/titos_handoff.json
EOF
step titos.3 <<- 'EOF'
	printf '{"app":"nothere"}' > /tmp/titos_handoff.json
EOF
run
expect "bad hand-offs: Titos again" "titos
titos
titos
titos
custom-mode off"

setup
step titos.1 <<- 'EOF'
	printf '{"app":"notes"}' > /tmp/titos_handoff.json
EOF
for i in 1 2 3 4 5 6 ; do
	step "notes.$i" <<- 'EOF'
		printf '{"app":"notes"}' > /tmp/titos_handoff.json
	EOF
done
run
expect "a loop of hand-offs stops after 5 apps" "titos
notes
notes
notes
notes
notes
titos
custom-mode off"

setup
printf '{"app":"notes","args":["--open","/x.md"]}' > /tmp/titos_handoff.json
run
expect "a hand-off waiting when titos.sh starts (app started outside Titos)" "notes --open /x.md
titos
custom-mode off"

# The hand-off's lines can't be written (/tmp full; here a folder in the file's place): no app,
# and the loop goes on to the Amazon UI, not ended with the screen as it is.
setup
step titos.1 <<- 'EOF'
	mkdir -p /tmp/titos_handoff.lines/x
	echo '{"app": "notes", "args": []}' > /tmp/titos_handoff.json
EOF
run
expect "hand-off, its lines can't be written: the loop goes on, the Amazon UI comes back" "titos
titos
custom-mode off"

# --- Crashes and the rescue screen (exit codes: 10 retry, 11 settings, 12 USB drive, 13 Amazon UI)

if grep -q titos-rescue "$ROOT/system/titos.sh" ; then
	setup
	step titos.1 <<- 'EOF'
		exit 1
	EOF
	run
	expect "one crash: Titos again" "titos
titos
custom-mode off"

	setup
	for i in 1 2 3 4 ; do step "titos.$i" <<- 'EOF'
		exit 139
	EOF
	done
	step rescue.1 <<- 'EOF'
		exit 10
	EOF
	run
	expect "3 crashes in 60 s: rescue, Retry" "titos
titos
titos
rescue
titos
titos
custom-mode off"

	setup
	for i in 1 2 3 ; do step "titos.$i" <<- 'EOF'
		exit 1
	EOF
	done
	step rescue.1 <<- 'EOF'
		exit 13
	EOF
	run
	expect "rescue, Amazon UI" "titos
titos
titos
rescue
custom-mode off"

	setup
	for i in 1 2 3 ; do step "titos.$i" <<- 'EOF'
		exit 1
	EOF
	done
	step rescue.1 <<- 'EOF'
		exit 12
	EOF
	step usb-ssh.2 <<- 'EOF'
		[ "$1" = cable ] && echo 1
	EOF
	step usb-ssh.3 <<- 'EOF'
		echo 1 > "$WORK/drive"
		(sleep 2 ; echo 0 > "$WORK/drive") &
	EOF
	step rescue.2 <<- 'EOF'
		exit 11
	EOF
	step rescue.3 <<- 'EOF'
		exit 13
	EOF
	run
	expect "rescue: USB drive (cable in), Settings missing, Amazon UI" "titos
titos
titos
rescue
usb-ssh cable
usb-ssh drive
usb-ssh wait
rescue
rescue
custom-mode off"

	setup
	for i in 1 2 3 ; do step "titos.$i" <<- 'EOF'
		exit 1
	EOF
	done
	step rescue.1 <<- 'EOF'
		exit 12
	EOF
	step usb-ssh.2 <<- 'EOF'
		[ "$1" = cable ] && echo 0
	EOF
	step rescue.2 <<- 'EOF'
		kill -SEGV $$
	EOF
	run
	expect "rescue: USB drive without the cable, then the rescue screen crashes: Amazon UI" "titos
titos
titos
rescue
usb-ssh cable
rescue
custom-mode off"

	# A Titos that crashes 25 s after each start: three of them take more than a minute, and
	# "3 crashes within 60 s" never came. Runs in a row that crashed soon after their start
	# (the fake clock: seconds since boot, moved by each run).
	setup
	echo 1000 > "$WORK/clock"
	export TITOS_UPTIME=$WORK/clock
	for i in 1 2 3 ; do step "titos.$i" <<- 'EOF'
		echo $(($(cat "$TITOS_UPTIME") + 25)) > "$TITOS_UPTIME"
		exit 1
	EOF
	done
	step rescue.1 <<- 'EOF'
		exit 13
	EOF
	run
	expect "3 runs in a row crash 25 s after their start: rescue" "titos
titos
titos
rescue
custom-mode off"

	# A run that lasted (10 minutes) between them: the count begins again.
	setup
	echo 1000 > "$WORK/clock"
	for i in 1 2 4 5 ; do step "titos.$i" <<- 'EOF'
		echo $(($(cat "$TITOS_UPTIME") + 25)) > "$TITOS_UPTIME"
		exit 1
	EOF
	done
	step titos.3 <<- 'EOF'
		echo $(($(cat "$TITOS_UPTIME") + 600)) > "$TITOS_UPTIME"
		exit 1
	EOF
	run
	unset TITOS_UPTIME
	expect "2 short runs crash, a long one, 2 short ones: no rescue" "titos
titos
titos
titos
titos
titos
custom-mode off"

	setup
	rm "$WORK/t/titos-rescue"
	for i in 1 2 3 ; do step "titos.$i" <<- 'EOF'
		exit 1
	EOF
	done
	run
	expect "no rescue binary: Amazon UI as before" "titos
titos
titos
custom-mode off"

	setup
	step titos.1 <<- 'EOF'
		exit 1
	EOF
	step titos.2 <<- 'EOF'
		touch /mnt/us/DISABLE_LAUNCHER
		exit 1
	EOF
	run
	expect "crash with /mnt/us/DISABLE_LAUNCHER: Amazon UI" "titos
titos
custom-mode off"

	for f in reboot titos_deploy titos_userstore ; do
		setup
		step titos.1 <<- EOF
			touch /tmp/$f
			exit 143
		EOF
		run
		case $f in
			reboot) want="titos
reboot" ;;
			titos_deploy) want="titos" ;;
			titos_userstore) want="titos
usb-ssh wait
titos
custom-mode off" ;;
		esac
		expect "non-zero exit with /tmp/$f: no crash" "$want"
	done
fi

# --- Updates (docs/titos/UPDATE.md §5): a tarball of this Titos folder with another ./titos (the
# fake "newtito") and VERSION 0.2.0, installed by the real kindle-install.sh.

package() {
	rm -rf "$WORK/pkg"
	cp -a "$WORK/t" "$WORK/pkg"
	rm -f "$WORK/pkg/info.log"
	fake "$WORK/pkg/titos" newtito
	echo "0.2.0 2 new" > "$WORK/pkg/VERSION"
	tar -C "$WORK/pkg" -czf /mnt/us/titos-update.tar.gz .
}

# Titos' first start downloads the update and quits for titos.sh to install it.
update_step() {
	step titos.1 <<- 'EOF'
		printf '/mnt/us/titos-update.tar.gz\n100\n' > /tmp/titos_update
	EOF
}

setup
package
update_step
step newtito.1 <<- 'EOF'
	echo "result $(cat /tmp/titos_update_result)" >> "$LOG"
	echo "pending $(cat .update-pending)" >> "$LOG"
	grep -qx 'o titos' .prev/.items && grep -qx 'o VERSION' .prev/.items && echo "kept titos, VERSION" >> "$LOG"
	[ -e /mnt/us/titos-update.tar.gz ] || echo "tarball removed" >> "$LOG"
	rm -f .update-pending
EOF
run
STOPS_WANT="2 2"
expect "update: installed, the new titos.sh starts the new Titos" "titos
newtito
result updated
pending 0.2.0 2 new
kept titos, VERSION
tarball removed
custom-mode off"

setup
package
update_step
step newtito.1 <<- 'EOF'
	exit 1
EOF
step newtito.2 <<- 'EOF'
	exit 139
EOF
step titos.2 <<- 'EOF'
	echo "result $(cat /tmp/titos_update_result)" >> "$LOG"
	echo "version $(cat VERSION)" >> "$LOG"
	[ -e .prev ] || [ -e .update-pending ] || echo "no .prev, no .update-pending" >> "$LOG"
EOF
run
STOPS_WANT="3 3"
expect "update crashes twice before its home screen: the previous version" "titos
newtito
newtito
titos
result rolled-back 0.2.0 2 new
version 0.1.0 1 old
no .prev, no .update-pending
custom-mode off"

setup
package
update_step
step newtito.1 <<- 'EOF'
	rm -f .update-pending
	exit 1
EOF
for i in 2 3 ; do step "newtito.$i" <<- 'EOF'
	exit 1
EOF
done
step rescue.1 <<- 'EOF'
	exit 14
EOF
run
STOPS_WANT="3 3"
expect "update confirmed, then crashes: rescue, Previous version" "titos
newtito
newtito
newtito
rescue
titos
custom-mode off"

setup
echo "not a tarball" > /mnt/us/titos-update.tar.gz
update_step
step titos.2 <<- 'EOF'
	echo "result $(cat /tmp/titos_update_result)" >> "$LOG"
	echo "version $(cat VERSION)" >> "$LOG"
EOF
run
expect "broken update: still the old Titos" "titos
titos
result update-failed
version 0.1.0 1 old
custom-mode off"

# A new Titos that hangs before its home screen (it never quits, never removes .update-pending):
# killed after TITOS_CONFIRM_WAIT seconds, twice, then the previous version.
setup
package
update_step
for i in 1 2 ; do step "newtito.$i" <<- 'EOF'
	exec sleep 30
EOF
done
step titos.2 <<- 'EOF'
	echo "result $(cat /tmp/titos_update_result)" >> "$LOG"
	echo "version $(cat VERSION)" >> "$LOG"
	[ -e .prev ] || [ -e .update-pending ] || [ -e .update-starts ] || echo "no .prev, no .update-pending, no .update-starts" >> "$LOG"
EOF
export TITOS_CONFIRM_WAIT=2
run
unset TITOS_CONFIRM_WAIT
STOPS_WANT="3 3"
expect "update hangs before its home screen: killed twice, the previous version" "titos
newtito
newtito
titos
result rolled-back 0.2.0 2 new
version 0.1.0 1 old
no .prev, no .update-pending, no .update-starts
custom-mode off"

# A new Titos whose start is only long (it imports hundreds of books before its first frame):
# it gives signs of life (/tmp/titos_starting changes, update::still_starting) for longer than
# TITOS_CONFIRM_WAIT, then draws its home screen. Not killed, the update confirmed.
setup
package
update_step
step newtito.1 <<- 'EOF'
	for beat in 1 2 3 4 5 ; do
		echo $beat > /tmp/titos_starting
		sleep 1
	done
	rm -f .update-pending /tmp/titos_starting
	echo "home screen" >> "$LOG"
	[ -e .update-starts ] || echo "no .update-starts left" >> "$LOG"
EOF
export TITOS_CONFIRM_WAIT=2
run
unset TITOS_CONFIRM_WAIT
STOPS_WANT="2 2"
expect "update starts slowly but gives signs of life: not killed, confirmed" "titos
newtito
home screen
custom-mode off"
grep -q "killed" "$WORK/t/info.log" && { echo "FAIL a slow start with signs of life was killed" ; FAILED=1 ; }

# Signs of life, then silence (the import done, a hang after it): killed TITOS_CONFIRM_WAIT
# seconds after the last one, twice, then the previous version.
setup
package
update_step
for i in 1 2 ; do step "newtito.$i" <<- 'EOF'
	echo 1 > /tmp/titos_starting
	sleep 1
	echo 2 > /tmp/titos_starting
	exec sleep 30
EOF
done
step titos.2 <<- 'EOF'
	echo "version $(cat VERSION)" >> "$LOG"
EOF
export TITOS_CONFIRM_WAIT=2
run
unset TITOS_CONFIRM_WAIT
STOPS_WANT="3 3"
grep -c "no sign of life for 2 s" "$WORK/t/info.log" >> "$WORK/got"
expect "update gives signs of life, then hangs: killed twice, the previous version" "titos
newtito
newtito
titos
version 0.1.0 1 old
custom-mode off
2"

# Signs of life for ever (a loop that never gets to the home screen): killed at
# TITOS_CONFIRM_MAX seconds all the same.
setup
package
update_step
for i in 1 2 ; do step "newtito.$i" <<- 'EOF'
	beat=0
	while : ; do
		beat=$((beat + 1))
		echo $beat > /tmp/titos_starting
		sleep 1
	done
EOF
done
step titos.2 <<- 'EOF'
	echo "version $(cat VERSION)" >> "$LOG"
EOF
export TITOS_CONFIRM_WAIT=2 TITOS_CONFIRM_MAX=4
run
unset TITOS_CONFIRM_WAIT TITOS_CONFIRM_MAX
STOPS_WANT="3 3"
grep -c "home screen in 4 s" "$WORK/t/info.log" >> "$WORK/got"
expect "update gives signs of life for ever: killed at the ceiling, twice, the previous version" "titos
newtito
newtito
titos
version 0.1.0 1 old
custom-mode off
2"

# The same hang, ended by the user (power held: everything dies), twice: the count is on
# /var/local, so the third start puts the previous version back without trying. (The loop's lock
# left in /tmp is a dead pid's: taken over, as after a kill.)
setup
package
update_step
for i in 1 2 ; do step "newtito.$i" <<- 'EOF'
	echo "power cycle" >> "$LOG"
	kill -9 "$(cat /tmp/titos-loop.lock/pid)" $$
EOF
done
step titos.2 <<- 'EOF'
	echo "version $(cat VERSION)" >> "$LOG"
	[ -e .prev ] || [ -e .update-pending ] || [ -e .update-starts ] || echo "no .prev, no .update-pending, no .update-starts" >> "$LOG"
EOF
run
run
run
STOPS_WANT="3 3"
expect "update hangs, power cycled twice: the previous version at the third start" "titos
newtito
power cycle
newtito
power cycle
titos
version 0.1.0 1 old
no .prev, no .update-pending, no .update-starts
custom-mode off"

# One start cut off, then the update works: confirmed, the count gone, no rollback.
setup
package
update_step
step newtito.1 <<- 'EOF'
	echo "power cycle" >> "$LOG"
	kill -9 "$(cat /tmp/titos-loop.lock/pid)" $$
EOF
step newtito.2 <<- 'EOF'
	echo "starts $(cat .update-starts)" >> "$LOG"
	rm -f .update-pending
	echo notes > /tmp/titos_app
EOF
step newtito.3 <<- 'EOF'
	[ -e .update-starts ] || echo "no .update-starts" >> "$LOG"
	[ -e .prev/.items ] && echo "still the update" >> "$LOG"
EOF
run
run
STOPS_WANT="2 2"
expect "update: one start cut off, the next confirmed: kept" "titos
newtito
power cycle
newtito
starts 2 0.2.0 2 new
notes
newtito
no .update-starts
still the update
custom-mode off"

# Not confirmed, but no failed start: Titos quit for /mnt/us (the USB drive) before its home
# screen, then crashed once. One failed start, not two: no rollback yet.
setup
package
update_step
step newtito.1 <<- 'EOF'
	touch /tmp/titos_userstore
EOF
step newtito.2 <<- 'EOF'
	exit 1
EOF
step newtito.3 <<- 'EOF'
	echo "starts $(cat .update-starts)" >> "$LOG"
	rm -f .update-pending
EOF
run
STOPS_WANT="2 2"
expect "update: a start that quit for the USB drive isn't a failed one" "titos
newtito
usb-ssh wait
newtito
newtito
starts 2 0.2.0 2 new
custom-mode off"

# A nearly full /var/local: 5000 KB free, the update needs 2000 KB (+4096 KB kept free). The room
# has to come from the version the last update kept (.prev), 1500 KB of it. $1 "linked": that
# file is identical to the installed one, a hard link to it, and deleting it frees nothing.
nearly_full() {
	setup
	package
	dd if=/dev/zero of="$WORK/t/big" bs=1024 count=1500 2> /dev/null
	mkdir "$WORK/t/.prev"
	echo "o big" > "$WORK/t/.prev/.items"
	if [ "$1" = linked ] ; then
		ln "$WORK/t/big" "$WORK/t/.prev/big"
	else
		dd if=/dev/urandom of="$WORK/t/.prev/big" bs=1024 count=1500 2> /dev/null
	fi
	echo 5000 > "$WORK/df-free"
	step titos.1 <<- 'EOF'
		printf '/mnt/us/titos-update.tar.gz\n2000\n' > /tmp/titos_update
	EOF
}

nearly_full linked
step titos.2 <<- 'EOF'
	echo "result $(cat /tmp/titos_update_result)" >> "$LOG"
	echo "version $(cat VERSION)" >> "$LOG"
	[ -e .prev/big ] && [ -e .prev/.items ] && echo "the kept version still there" >> "$LOG"
EOF
run
expect "nearly full, the kept version all hard links: refused, the kept version not deleted" "titos
titos
result update-failed
version 0.1.0 1 old
the kept version still there
custom-mode off"

nearly_full
step newtito.1 <<- 'EOF'
	echo "result $(cat /tmp/titos_update_result)" >> "$LOG"
	[ -e .prev/big ] || echo "the older kept version gone" >> "$LOG"
	rm -f .update-pending
EOF
run
STOPS_WANT="2 2"
expect "nearly full, the kept version its own files: removed for the room, installed" "titos
newtito
result updated
the older kept version gone
custom-mode off"

# Room beside the kept version, but the package doesn't unpack: the kept version stays (it
# was deleted before unpacking).
setup
mkdir "$WORK/t/.prev"
echo "o titos" > "$WORK/t/.prev/.items"
cp "$WORK/t/titos" "$WORK/t/.prev/titos"
echo "not a tarball" > /mnt/us/titos-update.tar.gz
update_step
step titos.2 <<- 'EOF'
	echo "result $(cat /tmp/titos_update_result)" >> "$LOG"
	[ -e .prev/titos ] && echo "the kept version still there" >> "$LOG"
EOF
run
expect "broken update, room to spare: the kept version not deleted" "titos
titos
result update-failed
the kept version still there
custom-mode off"

# --- Updates of the whole system: titos/ and the apps' folders (deploy/titos-release.sh).

# notes gets a new binary and a new file, and its app.conf removes old-junk; $1: one more app.
package_all() {
	package
	rm -rf "$WORK/all"
	mkdir -p "$WORK/all/notes" "$WORK/pkg/scripts/app-conf"
	echo 'CLEANUP="old-junk"' > "$WORK/pkg/scripts/app-conf/notes.conf"
	mv "$WORK/pkg" "$WORK/all/titos"
	echo new > "$WORK/all/notes/notes"
	echo new > "$WORK/all/notes/new-file"
	if [ -n "$1" ] ; then mkdir -p "$WORK/all/$1" && echo x > "$WORK/all/$1/a b" ; fi
	tar -C "$WORK/all" -czf /mnt/us/titos-update.tar.gz .
}

setup
package_all
update_step
step newtito.1 <<- 'EOF'
	echo "result $(cat /tmp/titos_update_result)" >> "$LOG"
	echo "notes $(cat ../notes/notes) $(cat ../notes/new-file)" >> "$LOG"
	[ -e ../notes/old-junk ] || echo "old-junk removed" >> "$LOG"
	echo "dirs $(tr '\n' ' ' < .prev/.dirs)" >> "$LOG"
	grep -qx 'o notes' ../notes/.prev/.items && grep -qx 'n new-file' ../notes/.prev/.items && echo "notes kept" >> "$LOG"
	rm -f .update-pending
EOF
run
STOPS_WANT="2 2"
expect "update with an app: both installed, the app's clean-up done" "titos
newtito
result updated
notes new new
old-junk removed
dirs titos notes
notes kept
custom-mode off"

setup
package_all
update_step
step newtito.1 <<- 'EOF'
	exit 1
EOF
step newtito.2 <<- 'EOF'
	exit 1
EOF
step titos.2 <<- 'EOF'
	echo "version $(cat VERSION)" >> "$LOG"
	echo "notes $(cat ../notes/notes)" >> "$LOG"
	[ -e ../notes/new-file ] || [ -e ../notes/.prev ] || [ -e .prev ] || echo "no new-file, no .prev" >> "$LOG"
EOF
run
STOPS_WANT="3 3"
expect "update with an app crashes: Titos and the app both back" "titos
newtito
newtito
titos
version 0.1.0 1 old
notes old
no new-file, no .prev
custom-mode off"

setup
package_all zzz
update_step
step titos.2 <<- 'EOF'
	echo "result $(cat /tmp/titos_update_result)" >> "$LOG"
	echo "version $(cat VERSION)" >> "$LOG"
	echo "notes $(cat ../notes/notes)" >> "$LOG"
	[ -e ../notes/new-file ] || [ -e ../notes/.prev ] || [ -e .prev ] || [ -e .update-stage ] || echo "nothing left over" >> "$LOG"
EOF
run
expect "an app of the update doesn't install: all the old version" "titos
titos
result update-failed
version 0.1.0 1 old
notes old
nothing left over
custom-mode off"

# Power lost while the update installs, between Titos' folder and notes' ($1 "before": notes not
# touched yet; "after": notes installed, the update not told yet). The installer the update
# runs (the installed one, copied to /tmp) stops everything; the next start, as after a reboot
# (/tmp emptied), puts Titos back too: not the new Titos with the old notes.
cut_off() {
	setup
	package_all
	update_step
	cp "$WORK/t/scripts/kindle-install.sh" "$WORK/real-kindle-install.sh"
	cat > "$WORK/t/scripts/kindle-install.sh" <<- EOF
	#! /bin/sh
	if [ "\$2" = notes ] ; then
		[ "$1" = after ] && sh "$WORK/real-kindle-install.sh" "\$@" > /dev/null 2>&1
		echo "power lost" >> "$LOG"
		kill -9 \$PPID "\$(cat /tmp/titos-loop.lock/pid)"
		exit 1
	fi
	exec sh "$WORK/real-kindle-install.sh" "\$@"
	EOF
	run
	# WORK may be in /tmp too.
	find /tmp -mindepth 1 -maxdepth 1 ! -name .titos-sh-test ! -path "$WORK" -exec rm -rf {} +
	step titos.2 <<- 'EOF'
		echo "result $(cat /tmp/titos_update_result)" >> "$LOG"
		echo "version $(cat VERSION)" >> "$LOG"
		echo "notes $(cat ../notes/notes)" >> "$LOG"
		[ -e ../notes/new-file ] || [ -e ../notes/.prev ] || [ -e .prev ] || [ -e .update-installing ] || [ -e .update-pending ] ||
			echo "nothing left over" >> "$LOG"
	EOF
	run
	STOPS_WANT="1 1"
	expect "update cut off $1 notes: Titos put back too" "titos
power lost
titos
result update-failed
version 0.1.0 1 old
notes old
nothing left over
custom-mode off"
}
cut_off before
cut_off after

setup
step titos.1 <<- 'EOF'
	touch /tmp/titos_rollback
EOF
run
expect "rollback without a previous version: Titos again" "titos
titos
custom-mode off"

setup
mkdir -p "$WORK/t/.deploy-old"
mv "$WORK/t/titos" "$WORK/t/.deploy-old/titos"
fake "$WORK/t/titos" newtito
printf 'titos\nlibs\n' > "$WORK/t/.deploy-items"
run
expect "install cut off while swapping: the old items back" "titos
custom-mode off"

# --- The way back to the Amazon UI (custom-mode.sh off) must not depend on /mnt/us/custom, a
# folder the user can delete over USB, nor leave the screen as it is when it fails.

# Titos' own copy of what goes to /mnt/us/custom (scripts/kindle/, in every release).
kit() {
	mkdir -p "$WORK/t/scripts/kindle"
	fake_mode "$WORK/t/scripts/kindle/custom-mode.sh" kit-custom-mode
}

# The folder deleted while the Amazon UI runs: put back from the kit before the Amazon UI stops.
setup
kit
cp "$ROOT/system/scripts/kindle-setup.sh" "$WORK/t/scripts/"
find /mnt/us/custom -delete
echo start/running > "$WORK/gui"
step kit-custom-mode.1 <<- 'EOF'
	echo stop/waiting > "$WORK/gui"
EOF
step titos.1 <<- 'EOF'
	cmp -s /mnt/us/custom/custom-mode.sh scripts/kindle/custom-mode.sh && echo "custom-mode.sh put back" >> "$LOG"
EOF
run
expect "/mnt/us/custom deleted: set up again from Titos' copy, Titos starts" "kit-custom-mode on
titos
custom-mode.sh put back
kit-custom-mode off"

# Deleted (or /mnt/us stale) while Titos runs: the Amazon UI comes back with Titos' copy, at once.
setup
kit
step titos.1 <<- 'EOF'
	find /mnt/us/custom -delete
EOF
run
expect "/mnt/us/custom gone when Titos quits: Titos' copy brings the Amazon UI back" "titos
kit-custom-mode off"

# `off` fails and the Amazon UI's job isn't started: once more with Titos' copy, then a restart,
# and Titos isn't opened by itself at that boot (the Amazon UI was asked for).
setup
kit
step custom-mode.1 <<- 'EOF'
	echo stop/waiting > "$WORK/gui"
	exit 1
EOF
step kit-custom-mode.1 <<- 'EOF'
	echo stop/waiting > "$WORK/gui"
	exit 1
EOF
run
[ -e "$WORK/t/.amazon-ui-once" ] && echo "flag written" >> "$LOG"
# The boot after: emergency.sh starts titos.sh a minute in, the Amazon UI up.
echo start/running > "$WORK/gui"
echo 75 > "$WORK/clock"
export TITOS_UPTIME=$WORK/clock
run
[ -e "$WORK/t/.amazon-ui-once" ] || echo "flag gone" >> "$LOG"
# Opened by hand a moment later: as ever.
run
unset TITOS_UPTIME
STOPS_WANT="2 2"
expect "custom-mode off fails, no Amazon UI: restart, the Amazon UI kept at that boot, Titos by hand after" "titos
custom-mode off
kit-custom-mode off
reboot
flag written
flag gone
custom-mode on
titos
custom-mode off"

# The mark left by that restart, and who starts titos.sh at the boot after. $1: what opens Titos
# at boot ("new": it says it started titos.sh; "old": installed before it did; "none").
after_restart() {
	setup
	echo asked > "$WORK/t/.amazon-ui-once"
	echo start/running > "$WORK/gui"
	echo 75 > "$WORK/clock"
	export TITOS_UPTIME=$WORK/clock TITOS_UPSTART=$WORK/upstart-titos.conf
	case $1 in
		new) cp "$ROOT/system/emergency.sh" /mnt/us/custom/titos-autostart.sh ;;
		old) grep -v TITOS_AUTOSTARTED "$ROOT/system/upstart/titos.conf" > "$TITOS_UPSTART" ;;
	esac
}
# The boot's own start (emergency.sh, the upstart job): turned down, whenever it comes.
after_restart new
echo 5000 > "$WORK/clock"
export TITOS_AUTOSTARTED=1
run
unset TITOS_AUTOSTARTED
[ -e "$WORK/t/.amazon-ui-once" ] || echo "mark gone" >> "$WORK/got"
STOPS_WANT="0 0"
expect "after the restart, started by the boot: the Amazon UI stays" "mark gone"
# Opened by hand a minute after the boot, before the autostarter or with none (the Paperwhite 12
# as installed): Titos starts.
for auto in new none ; do
	after_restart $auto
	fake "$WORK/t/scripts/autostart.sh" autostart
	[ $auto = none ] && step autostart.1 <<- 'EOF'
		exit 1
	EOF
	run
	grep -v '^autostart status' "$WORK/got" > "$WORK/got.new" ; mv "$WORK/got.new" "$WORK/got"
	expect "after the restart, opened by hand (opened at startup: $auto): Titos starts" "custom-mode on
titos
custom-mode off"
done
# An autostarter that doesn't say it started titos.sh (a Paperwhite's job from before): a start
# soon after the boot is taken for its own, as before; later, or with opening at startup off, not.
after_restart old
fake "$WORK/t/scripts/autostart.sh" autostart
run
STOPS_WANT="0 0"
expect "after the restart, an older autostarter, soon after the boot: the Amazon UI stays" "autostart status"
after_restart old
fake "$WORK/t/scripts/autostart.sh" autostart
step autostart.1 <<- 'EOF'
	exit 1
EOF
run
expect "after the restart, an older autostarter turned off: opened by hand, Titos starts" "autostart status
custom-mode on
titos
custom-mode off"
after_restart old
echo 700 > "$WORK/clock"
run
expect "after the restart, an older autostarter, 700 s after the boot: Titos starts" "custom-mode on
titos
custom-mode off"
unset TITOS_UPTIME TITOS_UPSTART

# `off` says it is done but the Amazon UI's job isn't started (nothing in its list to turn back
# on: exit status 0, the screen as it was): Titos' copy, then a restart. With no copy: a restart.
setup
kit
for f in custom-mode kit-custom-mode ; do step $f.1 <<- 'EOF'
	echo stop/waiting > "$WORK/gui"
EOF
done
run
[ -e "$WORK/t/.amazon-ui-once" ] && echo "flag written" >> "$WORK/got"
expect "custom-mode off says done, no Amazon UI: Titos' copy, then a restart" "titos
custom-mode off
kit-custom-mode off
reboot
flag written"
setup
step custom-mode.1 <<- 'EOF'
	echo stop/waiting > "$WORK/gui"
EOF
run
expect "custom-mode off says done, no Amazon UI, no copy: a restart" "titos
custom-mode off
reboot"
setup
kit
step custom-mode.1 <<- 'EOF'
	echo stop/waiting > "$WORK/gui"
EOF
run
expect "custom-mode off says done, no Amazon UI: Titos' copy brings it back, no restart" "titos
custom-mode off
kit-custom-mode off"

# The mark that keeps Titos from being opened at the boot after can't be written (here: a folder
# in its place; on a Kindle, /var/local full or read-only): no restart, or it would end in Titos
# again, and again. Said in the log.
setup
kit
mkdir "$WORK/t/.amazon-ui-once"
for f in custom-mode kit-custom-mode ; do step $f.1 <<- 'EOF'
	echo stop/waiting > "$WORK/gui"
	exit 1
EOF
done
run
grep -c "can't be written: not restarting" "$WORK/t/info.log" >> "$WORK/got"
expect "custom-mode off fails, the mark can't be written: no restart, said in the log" "titos
custom-mode off
kit-custom-mode off
1"

# `off` says it isn't done (a service didn't start again) but the Amazon UI is up: no restart.
setup
step custom-mode.1 <<- 'EOF'
	echo start/running > "$WORK/gui"
	exit 1
EOF
run
expect "custom-mode off fails, the Amazon UI up: no restart" "titos
custom-mode off"

# No custom-mode.sh anywhere (an install older than scripts/kindle/, the folder deleted): waited
# for, then a restart rather than the screen left as it is for ever.
setup
step titos.1 <<- 'EOF'
	find /mnt/us/custom -delete
EOF
export TITOS_CUSTOM_WAIT=1
run
unset TITOS_CUSTOM_WAIT
expect "no custom-mode.sh at all: restart" "titos
reboot"

# --- An app's launcher (system/app-launcher.sh, the template: here "demo", Titos' folder moved to
# the test's). pidof and pgrep are fakes: the real ones see the host's processes, and the
# launcher kills what pidof names.

launcher() {
	mkdir -p "$WORK/app"
	sed -e 's/@ID@/demo/g' -e 's/@NAME@/Demo/g' -e 's/@LIGHT@/0/' -e 's/@RETURN@/back/' -e '/^@[A-Z]*@$/d' \
		-e "s|/var/local/titos|$WORK/t|g" "$ROOT/system/app-launcher.sh" > "$WORK/app/demo.sh"
	fake "$WORK/app/demo" demo
	# titos.sh, started when the app quits: only said.
	fake "$WORK/t/titos.sh" titos.sh
	cat > "$WORK/bin/pidof" <<- 'EOF'
	#! /bin/sh
	[ "$1" = titos ] && pid=$(cat "$WORK/titos.pid" 2> /dev/null) && kill -0 "$pid" 2> /dev/null && echo "$pid" && exit 0
	exit 1
	EOF
	printf '#! /bin/sh\nexit 1\n' > "$WORK/bin/pgrep"
	chmod +x "$WORK/bin/pidof" "$WORK/bin/pgrep"
	rm -f "$WORK/titos.pid"
}

# A Titos that doesn't hear TERM (hung). $1 "zombie": nor is it gone after KILL (never reaped,
# so its pid stays: what a process stuck in the kernel looks like to pidof).
hung_titos() {
	if [ "$1" = zombie ] ; then
		sh -c 'sleep 60 & echo $! > "$WORK/titos.pid"; exec sleep 61' > /dev/null 2>&1 &
	else
		sh -c 'trap "" TERM; sleep 60 & echo $! > "$WORK/titos.pid"; wait' > /dev/null 2>&1 &
	fi
	HOLDER=$!
	while [ ! -s "$WORK/titos.pid" ] ; do sleep 1 ; done
}

run_launcher() {
	LAUNCHER_STATUS=0
	(cd "$WORK/app" && PATH="$WORK/bin:$PATH" timeout 60 sh ./demo.sh > /dev/null 2>&1) || LAUNCHER_STATUS=$?
	grep -v -e '^lipc-set-prop' "$LOG" | sed 's/ *$//' > "$WORK/got" || true
	# No watchers here.
	STOPS="1 1"
}

setup
launcher
hung_titos
export TITOS_QUIT_WAIT=2
run_launcher
[ -e /tmp/titos_deploy ] && echo "titos_deploy kept for titos.sh" >> "$WORK/got"
expect "launcher: Titos doesn't hear TERM: KILL, then the app" "demo
titos.sh
titos_deploy kept for titos.sh"

setup
launcher
hung_titos zombie
run_launcher
unset TITOS_QUIT_WAIT
kill "$HOLDER" 2> /dev/null
echo "status $LAUNCHER_STATUS" >> "$WORK/got"
[ -e /tmp/titos_deploy ] || echo "titos_deploy gone" >> "$WORK/got"
expect "launcher: Titos never quits: given up, /tmp/titos_deploy cleared" "status 1
titos_deploy gone"

# From the Amazon UI, /mnt/us/custom deleted: Titos' copy of custom-mode.sh, both ways.
setup
kit
launcher
find /mnt/us/custom -delete
echo start/running > "$WORK/gui"
step kit-custom-mode.1 <<- 'EOF'
	echo stop/waiting > "$WORK/gui"
EOF
run_launcher
expect "launcher from the Amazon UI, /mnt/us/custom deleted: Titos' copy, on and off" "kit-custom-mode on
demo
kit-custom-mode off"

# ...and `off` failing with the Amazon UI not up: a restart, Titos not opened at that boot.
setup
kit
launcher
echo start/running > "$WORK/gui"
step custom-mode.1 <<- 'EOF'
	echo stop/waiting > "$WORK/gui"
EOF
step custom-mode.2 <<- 'EOF'
	echo stop/waiting > "$WORK/gui"
	exit 1
EOF
step kit-custom-mode.1 <<- 'EOF'
	echo stop/waiting > "$WORK/gui"
	exit 1
EOF
run_launcher
[ -e "$WORK/t/.amazon-ui-once" ] && echo "flag written" >> "$WORK/got"
expect "launcher: custom-mode off fails, no Amazon UI: restart" "custom-mode on
demo
custom-mode off
kit-custom-mode off
reboot
flag written"

# ...and `off` saying done with the Amazon UI not up: the same restart.
setup
kit
launcher
echo start/running > "$WORK/gui"
for f in custom-mode.2 kit-custom-mode.1 ; do step $f <<- 'EOF'
	echo stop/waiting > "$WORK/gui"
EOF
done
run_launcher
expect "launcher: custom-mode off says done, no Amazon UI: Titos' copy, then a restart" "custom-mode on
demo
custom-mode off
kit-custom-mode off
reboot"

# ...and the mark can't be written: no restart.
setup
kit
launcher
mkdir "$WORK/t/.amazon-ui-once"
echo start/running > "$WORK/gui"
for f in custom-mode.2 kit-custom-mode.1 ; do step $f <<- 'EOF'
	echo stop/waiting > "$WORK/gui"
	exit 1
EOF
done
run_launcher
grep -c "can't be written: not restarting" "$WORK/app/info.log" >> "$WORK/got"
expect "launcher: custom-mode off fails, the mark can't be written: no restart" "custom-mode on
demo
custom-mode off
kit-custom-mode off
1"

# --- The real custom-mode.sh, run from Titos' folder with /mnt/us/custom deleted (what titos.sh
# and the apps' launcher fall back to): the power button's kaf-holder.lua is the one beside it,
# not the one that went with the folder. Every command that would touch the system is a fake.
system_fakes() {
	mkdir -p "$WORK/cm/bin"
	for c in stop start restart killall lua eips ; do fake "$WORK/cm/bin/$c" $c ; done
	printf '#! /bin/sh\nexit 1\n' > "$WORK/cm/bin/pidof"
	chmod +x "$WORK/cm/bin/pidof"
}
setup
system_fakes
mkdir -p "$WORK/t/scripts/kindle"
cp "$ROOT/system/custom-mode.sh" "$ROOT/system/kaf-holder.lua" "$WORK/t/scripts/kindle/"
find /mnt/us/custom -delete
(cd / && PATH="$WORK/cm/bin:$WORK/bin:$PATH" CUSTOM_STATE=$WORK/cm/state timeout 60 sh "$WORK/t/scripts/kindle/custom-mode.sh" on > /dev/null 2>&1) || true
grep '^lua' "$LOG" | sed "s|$WORK|WORK|" > "$WORK/got"
STOPS="1 1"
expect "custom-mode.sh from Titos' folder, /mnt/us/custom deleted: the holder beside it" "lua WORK/cm/state/kaf-holder.lua"
# Its log can't be written (here a folder in its place; on the Paperwhite 12, /mnt/us stale):
# the holder is started all the same, the script goes on to its end.
setup
system_fakes
mkdir -p "$WORK/t/scripts/kindle" /mnt/us/custom/custom-mode.log
cp "$ROOT/system/custom-mode.sh" "$ROOT/system/kaf-holder.lua" "$WORK/t/scripts/kindle/"
CM_STATUS=0
(cd / && PATH="$WORK/cm/bin:$WORK/bin:$PATH" CUSTOM_STATE=$WORK/cm/state timeout 60 sh "$WORK/t/scripts/kindle/custom-mode.sh" on > /dev/null 2>&1) || CM_STATUS=$?
grep '^lua' "$LOG" | sed "s|$WORK|WORK|" > "$WORK/got"
echo "exit status $CM_STATUS" >> "$WORK/got"
STOPS="1 1"
expect "custom-mode.sh on, its log not writable: the holder started, the script not ended there" "lua WORK/cm/state/kaf-holder.lua
exit status 0"

# From /mnt/us/custom, as ever: that folder's holder.
setup
system_fakes
cp "$ROOT/system/custom-mode.sh" /mnt/us/custom/custom-mode.sh
echo "-- the drive's" > /mnt/us/custom/kaf-holder.lua
(cd / && PATH="$WORK/cm/bin:$WORK/bin:$PATH" CUSTOM_STATE=$WORK/cm/state timeout 60 sh /mnt/us/custom/custom-mode.sh on > /dev/null 2>&1) || true
grep '^lua' "$LOG" | sed "s|$WORK|WORK|" > "$WORK/got"
grep -c "the drive's" "$WORK/cm/state/kaf-holder.lua" >> "$WORK/got"
STOPS="1 1"
expect "custom-mode.sh from /mnt/us/custom: that folder's holder" "lua WORK/cm/state/kaf-holder.lua
1"

# --- emergency.sh (/mnt/us/custom/titos-autostart.sh, the Oasis' start at boot): tells titos.sh
# the boot started it. Its paths moved to the test's, its wait cut.
setup
printf '#! /bin/sh\necho "titos.sh started${TITOS_AUTOSTARTED:+ by the boot}" >> "%s"\n' "$LOG" > "$WORK/t/titos.sh"
VARTMP=$(mktemp -d "$WORK/vartmp.XXXXXX")
sed -e "s|/var/local/titos|$WORK/t|g" -e "s|/var/tmp|$VARTMP|g" -e 's/sleep 20/sleep 0/' -e 's/^setsid //' \
	-e 's|> /dev/null 2>&1 < /dev/null &$||' "$ROOT/system/emergency.sh" > "$WORK/emergency.sh"
sh "$WORK/emergency.sh"
sh "$WORK/emergency.sh"
sed 's/ *$//' "$LOG" > "$WORK/got"
STOPS="1 1"
expect "emergency.sh: Titos started once a boot, told it's the boot's start" "titos.sh started by the boot"

# --- Opening at startup asked for from the drive (TITOS_AUTOSTART_ON / _OFF at the top of /mnt/us):
# the way to turn it on on the Paperwhite 12, where the installer leaves it off.

NOTE="/mnt/us/documents/Titos - open at startup.txt"
setup
fake "$WORK/t/scripts/autostart.sh" autostart
: > /mnt/us/TITOS_AUTOSTART_ON
run
[ -e /mnt/us/TITOS_AUTOSTART_ON ] || echo "file gone" >> "$WORK/got"
grep -q "starts: on" "$NOTE" && echo "said" >> "$WORK/got"
expect "TITOS_AUTOSTART_ON on the drive: autostart.sh on, the file gone, said in the Library" "autostart on
titos
custom-mode off
file gone
said"

# A folder does as well (some MTP clients can't make an empty file); with both, off.
setup
fake "$WORK/t/scripts/autostart.sh" autostart
mkdir /mnt/us/TITOS_AUTOSTART_ON /mnt/us/TITOS_AUTOSTART_OFF
run
[ -e /mnt/us/TITOS_AUTOSTART_ON ] || [ -e /mnt/us/TITOS_AUTOSTART_OFF ] || echo "both gone" >> "$WORK/got"
grep -q "starts: off" "$NOTE" && echo "said" >> "$WORK/got"
expect "TITOS_AUTOSTART_ON and _OFF (folders): off, both gone" "autostart off
titos
custom-mode off
both gone
said"

# Not on the charger (autostart.sh's exit status 3): the file stays for the next start.
setup
fake "$WORK/t/scripts/autostart.sh" autostart
: > /mnt/us/TITOS_AUTOSTART_ON
step autostart.1 <<- 'EOF'
	exit 3
EOF
run
[ -e /mnt/us/TITOS_AUTOSTART_ON ] && echo "file kept" >> "$WORK/got"
grep -q "charger" "$NOTE" && echo "said" >> "$WORK/got"
expect "TITOS_AUTOSTART_ON, no charger: nothing changed, the file kept, Titos starts" "autostart on
titos
custom-mode off
file kept
said"

# It failed otherwise (the root file system): not tried again at every start.
setup
fake "$WORK/t/scripts/autostart.sh" autostart
: > /mnt/us/TITOS_AUTOSTART_ON
step autostart.1 <<- 'EOF'
	exit 1
EOF
run
[ -e /mnt/us/TITOS_AUTOSTART_ON ] || echo "file gone" >> "$WORK/got"
grep -q "couldn't be turned on" "$NOTE" && echo "said" >> "$WORK/got"
expect "TITOS_AUTOSTART_ON, autostart.sh fails: the file gone, said, Titos starts" "autostart on
titos
custom-mode off
file gone
said"

# A request that can't be taken away (a folder with something in it; a read-only drive):
# answered once, not at every start.
setup
fake "$WORK/t/scripts/autostart.sh" autostart
mkdir /mnt/us/TITOS_AUTOSTART_ON
echo x > /mnt/us/TITOS_AUTOSTART_ON/file
run
run
run
[ -e /mnt/us/TITOS_AUTOSTART_ON ] && echo "still there" >> "$WORK/got"
STOPS_WANT="3 3"
expect "TITOS_AUTOSTART_ON that can't be removed: autostart.sh on once, not at every start" "autostart on
titos
custom-mode off
custom-mode on
titos
custom-mode off
custom-mode on
titos
custom-mode off
still there"

# Nothing asked: autostart.sh isn't run.
setup
fake "$WORK/t/scripts/autostart.sh" autostart
run
expect "No TITOS_AUTOSTART_* file: autostart.sh not run" "titos
custom-mode off"

# --- The Paperwhite 12's upstart job (system/upstart/titos.conf): what it runs at framework_ready,
# with its paths moved to the test's and its waits shortened (/mnt/us is the test's tmpfs).

boot_job() {
	VARTMP=$(mktemp -d "$WORK/vartmp.XXXXXX")
	printf '#! /bin/sh\necho "titos.sh started${TITOS_AUTOSTARTED:+ by the boot}" >> "%s"\n' "$LOG" > "$WORK/t/titos.sh"
	# The script the job hands to sh: the lines between its two quotes.
	sed -n "/setsid sh -c '/,/^	' >/p" "$ROOT/system/upstart/titos.conf" | sed -e '1d' -e '$d' \
		-e "s|/var/local/titos|$WORK/t|g" -e "s|/var/tmp|$VARTMP|g" \
		-e 's/-lt 90/-lt 2/' -e 's/sleep 20/sleep 0/' -e 's/sleep 2$/sleep 1/' > "$WORK/job.sh"
	grep -q 'exec sh' "$WORK/job.sh" || echo "job not read" >> "$LOG"
	timeout 30 sh "$WORK/job.sh" > /dev/null 2>&1 || true
	echo "job ended" >> "$LOG"
	sed 's/ *$//' "$LOG" > "$WORK/got"
	STOPS="1 1"
}

setup
: > "$WORK/t/autostart"
boot_job
expect "upstart job: /mnt/us readable, the flag there: Titos started, told it's the boot's start" "titos.sh started by the boot
job ended"

setup
boot_job
expect "upstart job: no flag (Open at startup off): nothing" "job ended"

setup
: > "$WORK/t/autostart"
: > /mnt/us/DISABLE_LAUNCHER
boot_job
expect "upstart job: DISABLE_LAUNCHER: nothing" "job ended"

# /mnt/us never readable (stale for longer than the wait): DISABLE_LAUNCHER can't be seen, so
# Titos isn't started (it was: the check read "no such file").
setup
: > "$WORK/t/autostart"
find /mnt/us -mindepth 1 -delete
boot_job
[ -e "$VARTMP/titos-autostarted" ] && echo "boot mark left" >> "$WORK/got"
expect "upstart job: /mnt/us never readable: Titos not started" "job ended"

# --- scripts/usb-ssh.sh keeps its log small (it grew for ever on /var/local). A command it
# doesn't know: the log is seen to, then only the usage.

usb_log() {
	USB_LOG=$WORK/usb-ssh.log
	i=0
	while [ $i -lt "$1" ] ; do
		echo "Tue Dec 22 08:00:00 +07 2026 line $i of the log, as long as a real one is, more or less"
		i=$((i + 1))
	done > "$USB_LOG"
	USB_SSH_LOG=$USB_LOG sh "$ROOT/system/scripts/usb-ssh.sh" "${2:-nothing}" > /dev/null 2>&1 || true
}
usb_check() {
	if eval "$2" ; then
		echo "ok   $1"
	else
		echo "FAIL $1"
		FAILED=1
	fi
}
setup
usb_log 2000
usb_check "usb-ssh.log over 64 KB: its last 32 KB, whole lines, the last one kept" \
	'[ "$(stat -c %s "$USB_LOG")" -le 32768 ] && [ "$(stat -c %s "$USB_LOG")" -gt 30000 ] && head -n 1 "$USB_LOG" | grep -q "^Tue Dec 22 .* more or less$" && tail -n 1 "$USB_LOG" | grep -q "line 1999 "'
usb_log 300
usb_check "usb-ssh.log under 64 KB: left as it is" '[ "$(wc -l < "$USB_LOG")" = 300 ]'
usb_log 2000 cable
usb_check "usb-ssh.sh cable (asked every few seconds): the log not looked at" '[ "$(wc -l < "$USB_LOG")" = 2000 ]'

exit $FAILED
