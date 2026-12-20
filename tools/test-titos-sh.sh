#! /bin/sh
# Host test of system/titos.sh's loop (hand-offs, crash restarts, the rescue screen), without a
# Kindle: a fake ./titos, apps and titos-rescue that follow a scenario, fake lipc-*/initctl/
# custom-mode.sh on PATH, all in a temporary folder. /tmp and /mnt/us are tmpfs of their own
# (unshare: a user and mount namespace), so the real /tmp is untouched.
#   tools/test-titos-sh.sh            all the scenarios
#   tools/test-titos-sh.sh -v         with each scenario's log
set -e
# Titos' loop, not where the files go: without the Voyage's store on /mnt/us (deploy/kindle-install.sh),
# which tools/test-installer.sh covers (install, update, rollback, deploy).
export KINDLE_INSTALL_STORE=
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
	rm -f "$WORK"/count.*
	fake "$WORK/t/titos" titos
	fake "$WORK/t/titos-rescue" rescue
	fake "$WORK/t/apps/notes.sh" notes
	fake "$WORK/t/apps/files.sh" files
	fake "$WORK/t/scripts/usb-ssh.sh" usb-ssh
	fake "$WORK/t/scripts/power-watch.sh" power-watch
	fake /mnt/us/custom/custom-mode.sh custom-mode
	fake "$WORK/bin/lipc-set-prop" lipc-set-prop
	fake "$WORK/bin/reboot" reboot
	cat > "$WORK/bin/lipc-get-prop" <<- 'EOF'
	#! /bin/sh
	case "$2" in
		driveModeState) cat "$WORK/drive" 2> /dev/null || echo 0 ;;
		state) cat "$WORK/powerd" 2> /dev/null || echo active ;;
		*) echo 0 ;;
	esac
	EOF
	printf '#! /bin/sh\necho "lab126_gui stop/waiting"\n' > "$WORK/bin/initctl"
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

exit $FAILED
