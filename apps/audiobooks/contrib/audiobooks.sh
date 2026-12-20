#! /bin/sh
# Start Audiobooks on a jailbroken Kindle Oasis 3 (FW 5.18.2), installed in
# /var/local/audiobooks. The library (library.json, covers/) stays there; the audio files
# are anywhere under /mnt/us (AUDIOBOOKS_ROOT in config.sh to start the browser elsewhere).
# Sound needs Bluetooth headphones connected (the Kindle has no speaker): without them
# the playback goes on silently.
#
# Started from Titos' Applications menu (`apps/audiobooks.sh --from-titos`: Titos has quit and
# `titos.sh` starts it again when this returns), or over SSH (`mise run audiobooks:run`).
# Otherwise Audiobooks and Titos share the screen, so whatever was showing (Titos or the
# Amazon UI) is stopped first and comes back when Audiobooks quits.
# `powerd` must keep running: it handles the power button, sleep and the frontlight.
#
# Background playback: Home while playing (or "Play in background") gives the screen back
# without stopping the sound. The binary then creates $BACKGROUND and keeps running on its
# own: this script returns as if it had quit (Titos comes back, its status bar shows the
# file playing). Started again (Titos' Applications menu, or a tap on that status bar), it
# finds that process, creates $FOREGROUND for it to take the screen back, and waits again.
# Only when Titos is there to come back to: not over the Amazon UI.
#
# `--open <path>` (File Manager): plays the book of that audio file. Playing in the background,
# the running process gets it on its control channel (`/tmp/now_playing.ctl`, a FIFO).

CUSTOM_MODE=/mnt/us/custom/custom-mode.sh
TITOS_SH=/var/local/titos/titos.sh
ESCAPE=/mnt/us/DISABLE_LAUNCHER
BACKGROUND=/tmp/audiobooks_background
FOREGROUND=/tmp/audiobooks_foreground

cd "$(dirname "$0")" || exit 1

FROM_TITOS=0
OPEN=
while [ $# -gt 0 ] ; do
	case "$1" in
		--from-titos) FROM_TITOS=1 ;;
		--open) OPEN=$2 ; shift ;;
	esac
	shift
done
CONTROL=/tmp/now_playing.ctl

# BusyBox `pgrep -x` doesn't match `./audiobooks`, `pidof` does.
RUNNING=$(pidof audiobooks)
if [ -n "$RUNNING" ] && [ ! -e "$BACKGROUND" ] ; then
	echo "Audiobooks is already running."
	exit 0
fi

if [ -e "$ESCAPE" ] ; then
	echo "$ESCAPE exists: not starting Audiobooks."
	exit 0
fi

# Stopping the framework (or Titos) sends TERM around: ignore it until Audiobooks starts.
trap "" TERM
RETURN_TO=titos
if [ "$FROM_TITOS" = 1 ] ; then
	RETURN_TO=caller
elif pidof titos > /dev/null ; then
	# titos.sh: don't bring the Amazon UI back when Titos quits.
	touch /tmp/titos_deploy
	# shellcheck disable=SC2046
	kill $(pidof titos)
	while pidof titos > /dev/null ; do sleep 1 ; done
elif initctl status lab126_gui 2> /dev/null | grep -q 'start/' ; then
	RETURN_TO=amazon
fi
# Both may run (Titos started while the Amazon UI was up): the Amazon UI always goes.
if initctl status lab126_gui 2> /dev/null | grep -q 'start/' ; then
	sh "$CUSTOM_MODE" on || exit 1
fi
trap - TERM

# shellcheck disable=SC1091
[ -e config.sh ] && . ./config.sh

export LD_LIBRARY_PATH="libs:${LD_LIBRARY_PATH}"

# Same as titos.sh: chrono can't read Amazon's /etc/localtime, hand it the offset.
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

userstore_ready() {
	[ "$(lipc-get-prop com.lab126.volumd driveModeState 2> /dev/null)" = 0 ] && ls /mnt/us/documents > /dev/null 2>&1
}

[ -e info.log ] && [ "$(stat -c '%s' info.log)" -gt $((1<<18)) ] && mv info.log archive.log
lipc-set-prop -i com.lab126.powerd touchScreenSaverTimeout 1 2> /dev/null
# powerd's automatic brightness would change the light Titos set (Titos turns it off while it
# runs and back on when it quits): off while Audiobooks runs too, restored after.
FL_AUTO=$(lipc-get-prop com.lab126.powerd flAuto 2> /dev/null)
[ "${FL_AUTO:-0}" != 0 ] && lipc-set-prop -i com.lab126.powerd flAuto 0 2> /dev/null
# Turning it back on when Titos quits has already moved the light: Titos' levels again
# ([light] on, intensity and warmth in its titos.toml, in percent; powerd's levels go to 24).
TITOS_SETTINGS=/var/local/titos/titos.toml
titos_light() {
	awk -v key="$1" '/^\[/ { section = ($0 == "[light]") } section && $1 == key { print $3 }' "$TITOS_SETTINGS"
}
if [ "$RETURN_TO" != amazon ] && [ -e "$TITOS_SETTINGS" ] && [ "$(titos_light on)" = true ] ; then
	for pair in intensity:flIntensity warmth:currentAmberLevel ; do
		LEVEL=$(titos_light "${pair%%:*}" | awk '{ printf "%d", $1 / 100 * 24 + 0.5 }')
		[ -n "$LEVEL" ] && lipc-set-prop -i com.lab126.powerd "${pair#*:}" "$LEVEL" 2> /dev/null
	done
fi

if [ -n "$RUNNING" ] ; then
	# Playing in the background: take the screen back.
	PID=$RUNNING
	echo "--- foreground $(date)" >> info.log
	touch "$FOREGROUND"
	# The FIFO is open in the process (read and write): writing to it doesn't block. A command
	# wakes it to find $FOREGROUND (it doesn't poll for it).
	if [ -p "$CONTROL" ] ; then
		if [ -n "$OPEN" ] ; then printf 'open %s\n' "$OPEN" > "$CONTROL" ; else echo foreground > "$CONTROL" ; fi
	fi
	i=0
	while [ -e "$BACKGROUND" ] && [ $i -lt 10 ] && kill -0 "$PID" 2> /dev/null ; do sleep 1 ; i=$((i + 1)) ; done
else
	rm -f "$BACKGROUND" "$FOREGROUND"
	ALLOW_BACKGROUND=0
	[ "$RETURN_TO" != amazon ] && ALLOW_BACKGROUND=1
	echo "--- start $(date)" >> info.log
	# In its own session, a grandchild of this script: it may outlive it (background playback),
	# and init reaps it, so `kill -0` tells when it's gone.
	set --
	[ -n "$OPEN" ] && set -- --open "$OPEN"
	PID=$(AUDIOBOOKS_BACKGROUND=$ALLOW_BACKGROUND LIBC_FATAL_STDERR_=1 \
		sh -c 'setsid ./audiobooks "$@" >> info.log 2>&1 < /dev/null & echo $!' sh "$@")
fi
# Until it quits, or goes to the background.
while kill -0 "$PID" 2> /dev/null && [ ! -e "$BACKGROUND" ] ; do sleep 1 ; done
[ "${FL_AUTO:-0}" != 0 ] && lipc-set-prop -i com.lab126.powerd flAuto "$FL_AUTO" 2> /dev/null

if [ -e "$BACKGROUND" ] ; then
	echo "--- background $(date)" >> info.log
else
	echo "--- exit $(date)" >> info.log
	# Kill the lipc-wait-event children left behind (only orphans: their parent is now init).
	# BusyBox pgrep has no regex alternation, and they ignore TERM: match the command lines, -9
	# (as system/app-launcher.sh, the other apps' launcher).
	for pid in $(pidof lipc-wait-event) ; do
		[ "$(cut -d ' ' -f 4 "/proc/$pid/stat" 2> /dev/null)" = 1 ] || continue
		case "$(tr '\0' ' ' < "/proc/$pid/cmdline" 2> /dev/null)" in
			*"com.lab126.powerd goingToScreenSaver"*|*"com.lab126.volumd userstoreUnAvailable"*|*"com.lab126.wifid cmConnected"*)
				kill -9 "$pid" 2> /dev/null ;;
		esac
	done
fi
sync

# /mnt/us went to the PC: wait for it before starting anything that reads it.
if [ -e /tmp/audiobooks_userstore ] ; then
	rm -f /tmp/audiobooks_userstore
	command -v eips > /dev/null 2>&1 && { eips -c ; eips 2 2 "USB drive mode: eject the Kindle on the PC." ; } > /dev/null 2>&1
	while ! userstore_ready ; do sleep 2 ; done
fi

if [ "$RETURN_TO" = caller ] ; then
	exit 0
elif [ "$RETURN_TO" = titos ] && [ -e "$TITOS_SH" ] ; then
	exec sh "$TITOS_SH"
else
	sh "$CUSTOM_MODE" off
fi
