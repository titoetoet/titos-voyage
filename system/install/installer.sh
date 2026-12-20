#! /bin/sh
# Titos' installer, run on the Kindle by the KPM package "titos" and the "Titos" entry of its
# Library (system/install/Titos.sh,
# which carries this file: deploy/installer-build.sh). docs/titos/INSTALL.md.
#
#   sh installer.sh install   download the latest release for this Kindle, install it, open Titos
#                             (;kpm install titos, and Titos.sh's on_install once it's in the Library)
#   sh installer.sh run       open Titos; not installed yet: install it (tapping "Titos")
#   sh installer.sh remove    "Titos" was deleted from the Library: don't open Titos at startup
#                             any more (Titos itself, the books and notes stay)
#
# Never leaves half a Titos: everything is checked (the Kindle, the room, the download's size and
# sha256, its build) before anything is installed, each folder is installed whole by the
# release's own kindle-install.sh, and a failure takes away the folders this run created.
# What went wrong is on the screen, in "Titos install - error.txt" in the Library, and in
# /mnt/us/titos-install.log.
#
# The variables below can be moved for the tests (tools/test-installer.sh).

# BusyBox awk crashes with IFS in its environment (system/titos.sh).
unset IFS
PATH=/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:$PATH

RELEASES=${TITOS_RELEASES:-https://github.com/titoetoet/titos-voyage/releases/latest/download/}
LOCAL=${TITOS_LOCAL:-/var/local}
US=${TITOS_USERSTORE:-/mnt/us}
USID=${TITOS_USID:-/proc/usid}
# Where the firmware's dynamic loader is (its float ABI).
LIB=${TITOS_LIB:-/lib}
STATE=${TITOS_STATE:-/var/tmp}
TITOS=$LOCAL/titos
DOWNLOADS=$US/.titos-install
STAGE=$LOCAL/.titos-install
LOG=$US/titos-install.log
ERROR_TXT="$US/documents/Titos install - error.txt"
HANDOFF=${TITOS_HANDOFF_FILE:-/tmp/titos_handoff.json}
LOCK=$STATE/titos-installer.lock
FBINK=$US/libkh/bin/fbink
# Room kept besides the package (KB), as kindle-install.sh does.
MARGIN=8192
# The Voyage's /var/local (about 60 MB) can't hold Titos (about 57 MB): the package unpacks into
# this store on the drive, and Titos' folders in $LOCAL hold the small files and links to the
# big ones (the release's kindle-install.sh --unpack). What stays in $LOCAL, about (KB):
STORE=$US/.titos-store
LOCAL_NEED=${TITOS_LOCAL_NEED:-12288}
KIT=$STATE/titos-install-kit
export KINDLE_INSTALL_STORE="$STORE" KINDLE_INSTALL_ROOT="$LOCAL"

log() {
	echo "$(date '+%F %T') $*" >> "$LOG"
}

# A line on the screen, over whatever shows (the Amazon UI): FBInk from the jailbreak, else eips.
ROW=0
draw() {
	[ -n "$TITOS_QUIET" ] && return 0
	if [ -x "$FBINK" ]; then
		"$FBINK" -q -m -y $(($1 + 8)) "$2" > /dev/null 2>&1
	else
		eips 2 $(($1 + 8)) "$2" > /dev/null 2>&1
	fi
}
say() {
	log "$*"
	draw $ROW "$*"
	ROW=$((ROW + 2))
}

clear_screen() {
	ROW=0
	[ -n "$TITOS_QUIET" ] && return 0
	if [ -x "$FBINK" ]; then "$FBINK" -q -c > /dev/null 2>&1; else eips -c > /dev/null 2>&1; fi
}

# Stops with a reason: on the screen, and in the Library where it stays after the screen is redrawn.
fail() {
	say "Titos wasn't installed:"
	say "$1"
	[ -n "$2" ] && say "$2"
	log "FAILED: $1 $2"
	{
		echo "Titos wasn't installed."
		echo
		echo "$1"
		[ -n "$2" ] && echo "$2"
		echo
		echo "Tap \"Titos\" in the Library to try again. Details: titos-install.log on the Kindle's drive."
	} > "$ERROR_TXT.new" 2> /dev/null && mv -f "$ERROR_TXT.new" "$ERROR_TXT"
	cleanup
	exit 1
}

CREATED=""
cleanup() {
	rm -rf "$STAGE"
	# Folders this run created and didn't finish: gone, so the next try starts clean.
	for d in $CREATED; do rm -rf "${LOCAL:?}/$d"; done
	CREATED=""
	# The store of this run, now that nothing links to it.
	[ -f "$KIT/titos/scripts/kindle-install.sh" ] && sh "$KIT/titos/scripts/kindle-install.sh" --gc >> "$LOG" 2>&1
	rm -rf "$KIT"
	rm -rf "$LOCK"
}

# This is Titos for the Kindle Voyage (github.com/titoetoet/titos-voyage): the other Kindles have
# their own. The Voyage by its device code, with the same rule and codes as
# crates/graphics/src/device.rs and system/scripts/kindle-model.sh (tools/test-installer.sh checks
# they agree): a serial starting with B or 9 has its code in characters 3 and 4. Its firmware
# (5.13.6, the last) is soft-float: a hard-float one is refused. The package's name in the
# manifest stays "oasis2" (the soft-float build, home::version::PLATFORM).
platform() {
	usid=$(head -c 16 "$USID" 2> /dev/null)
	case $usid in
		B* | 9*)
			case $(printf %s "$usid" | cut -c 3-4 | tr a-f A-F) in
				13 | 54 | 2A | 4F | 52 | 53) ;;
				*) return 1 ;;
			esac ;;
		*) return 1 ;;
	esac
	[ -e "$LIB/ld-linux-armhf.so.3" ] && [ ! -e "$LIB/ld-linux.so.3" ] && return 1
	echo oasis2
}

installed() {
	[ -f "$TITOS/titos.sh" ] && [ -f "$TITOS/VERSION" ] && [ -x "$TITOS/titos" ]
}

free_kb() {
	df -kP "$1" 2> /dev/null | awk 'NR == 2 { print $4 }'
}

# A field of the package for $PLATFORM in latest.json (titos-release.sh writes it one field a line).
package_field() {
	awk -v p="\"$PLATFORM\"" -v f="\"$2\"" '
		$1 == p":" { inside = 1; next }
		inside && /}/ { exit }
		inside && $1 == f":" { v = $2; sub(/,$/, "", v); gsub(/"/, "", v); print v; exit }
	' "$1"
}

top_field() {
	awk -v f="\"$2\"" '$1 == f":" { v = $2; sub(/,$/, "", v); gsub(/"/, "", v); print v; exit }' "$1"
}

sha256() {
	if command -v sha256sum > /dev/null 2>&1; then
		sha256sum "$1" | cut -d ' ' -f 1
	else
		openssl dgst -sha256 "$1" | sed 's/.*= *//'
	fi
}

fetch() {
	curl -fsSL --connect-timeout 20 --max-time 60 --proto =https,http "$1" -o "$2"
}

# Opens Titos (it stops the Amazon UI first), detached: this script ends, Titos stays.
open_titos() {
	rm -rf "$LOCK"
	[ -n "$TITOS_NO_START" ] && return 0
	pidof titos > /dev/null 2>&1 && return 0
	setsid sh "$TITOS/titos.sh" > /dev/null 2>&1 < /dev/null &
}

take_lock() {
	mkdir -p "$STATE"
	if ! mkdir "$LOCK" 2> /dev/null; then
		other=$(cat "$LOCK/pid" 2> /dev/null)
		if [ -n "$other" ] && kill -0 "$other" 2> /dev/null; then
			log "Already running (pid $other)."
			exit 0
		fi
		rm -rf "$LOCK"
		mkdir "$LOCK" || exit 1
	fi
	echo $$ > "$LOCK/pid"
}

install() {
	take_lock
	trap 'cleanup; exit 1' INT TERM
	clear_screen
	say "Installing Titos"
	log "--- install, $(cat "$USID" 2> /dev/null | cut -c 1-6)…"

	PLATFORM=$(platform) || fail "This Kindle isn't a Kindle Voyage." "This Titos is for the Voyage only."

	if installed; then
		# Already there (the KPM package upgraded, the Library indexed Titos.sh again): newer
		# versions come through Titos' own Software update. Only what lives on /mnt/us is
		# put back, in case it went; Titos opens from the Library ("run").
		log "Titos is already installed: /mnt/us set up again."
		sh "$TITOS/scripts/kindle-setup.sh" "$TITOS" >> "$LOG" 2>&1
		rm -f "$ERROR_TXT"
		rm -rf "$LOCK"
		return 0
	fi

	mkdir -p "$DOWNLOADS" || fail "Can't write to the Kindle's drive."
	MANIFEST=$DOWNLOADS/latest.json
	say "Looking for the latest release…"
	# Wi-Fi was on for kpm a moment ago; give it a minute if it's waking up.
	i=0
	until fetch "${RELEASES%/}/latest.json" "$MANIFEST"; do
		i=$((i + 1))
		[ $i -ge 6 ] && fail "Can't reach GitHub." "Turn Wi-Fi on, then tap \"Titos\" in the Library."
		sleep 10
	done
	VERSION=$(top_field "$MANIFEST" version)
	BUILD=$(top_field "$MANIFEST" build)
	URL=$(package_field "$MANIFEST" url)
	SIZE=$(package_field "$MANIFEST" size)
	SHA=$(package_field "$MANIFEST" sha256)
	UNPACKED=$(package_field "$MANIFEST" unpacked)
	[ -n "$URL" ] || fail "There's no Titos for this Kindle ($PLATFORM) in the latest release."
	case $SIZE$UNPACKED$BUILD in *[!0-9]* | "") fail "The release's manifest isn't readable." ;; esac
	case $URL in
		http://* | https://*) ;;
		*/* | *[!A-Za-z0-9._-]*) fail "The release's manifest isn't readable." ;;
		*) URL=${RELEASES%/}/$URL ;;
	esac
	log "Titos $VERSION build $BUILD, $PLATFORM: $URL ($SIZE bytes, $UNPACKED KB unpacked)"

	# On the drive: the download and the store it unpacks into.
	need=$((SIZE / 1024 + UNPACKED + MARGIN))
	have=$(free_kb "$US")
	[ "${have:-0}" -ge "$need" ] || fail "Not enough room on the Kindle: $((need / 1024)) MB are needed, $((${have:-0} / 1024)) MB are free." "Remove a few books, then try again."
	need=$((LOCAL_NEED + MARGIN))
	have=$(free_kb "$LOCAL")
	[ "${have:-0}" -ge "$need" ] || fail "Not enough room in $LOCAL: $((need / 1024)) MB are needed, $((${have:-0} / 1024)) MB are free."

	PKG=$DOWNLOADS/titos-$BUILD-$PLATFORM.tar.gz
	# Another build's leftovers.
	for f in "$DOWNLOADS"/titos-*; do
		case $f in "$PKG" | "$PKG.part") ;; *) rm -f "$f" ;; esac
	done
	if ! [ -f "$PKG" ] || [ "$(sha256 "$PKG")" != "$SHA" ]; then
		rm -f "$PKG"
		say "Downloading Titos $VERSION ($((SIZE / 1048576)) MB)…"
		curl -fsSL -C - --retry 3 --connect-timeout 30 --speed-limit 1024 --speed-time 60 \
			--proto =https,http --max-filesize "$SIZE" -o "$PKG.part" "$URL" 2>> "$LOG" &
		CURL=$!
		last=""
		while kill -0 $CURL 2> /dev/null; do
			got=$(stat -c %s "$PKG.part" 2> /dev/null || echo 0)
			pct=$((got * 100 / SIZE))
			if [ "$pct" != "$last" ] && [ $((pct % 10)) = 0 ]; then
				draw $ROW "$pct %"
				last=$pct
			fi
			sleep 2
		done
		wait $CURL || fail "The download stopped." "Check Wi-Fi, then tap \"Titos\" in the Library: it goes on where it stopped."
		ROW=$((ROW + 2))
		[ "$(stat -c %s "$PKG.part")" = "$SIZE" ] || { rm -f "$PKG.part"; fail "The download isn't the right size." "Tap \"Titos\" in the Library to try again."; }
		[ "$(sha256 "$PKG.part")" = "$SHA" ] || { rm -f "$PKG.part"; fail "The download is damaged (sha256)." "Tap \"Titos\" in the Library to try again."; }
		mv -f "$PKG.part" "$PKG"
	fi

	say "Unpacking…"
	rm -rf "$STAGE" "$KIT"
	mkdir -p "$KIT" || fail "Can't write to $STATE."
	# The release's own unpacker first, alone.
	gzip -dc "$PKG" | tar -C "$KIT" -xf - titos/scripts/kindle-install.sh 2>> "$LOG"
	grep -q -- '--unpack' "$KIT/titos/scripts/kindle-install.sh" 2> /dev/null || fail "The package has no installer for the Voyage: it's older than this page."
	sh "$KIT/titos/scripts/kindle-install.sh" --unpack "$PKG" "$STAGE" "$UNPACKED" >> "$LOG" 2>&1 || fail "The package didn't unpack." "Details: titos-install.log."
	read -r _ got_build _ < "$STAGE/titos/VERSION" 2> /dev/null
	[ "$got_build" = "$BUILD" ] || fail "The package isn't the release it says (build ${got_build:-?}, not $BUILD)."
	[ -f "$STAGE/titos/scripts/kindle-install.sh" ] || fail "The package has no installer: it's older than this page."

	say "Installing…"
	cp "$STAGE/titos/scripts/kindle-install.sh" "$STATE/titos-kindle-install.sh" || fail "Can't write to $STATE."
	# Titos first, then the apps beside it (/var/local/<app>), as an update does.
	dirs=titos
	for f in "$STAGE"/*; do
		d=${f##*/}
		[ "$d" = titos ] && continue
		case $d in *[!a-z0-9-]*) fail "The package has a folder it shouldn't: $d." ;; esac
		[ -d "$f" ] && dirs="$dirs $d"
	done
	for d in $dirs; do
		[ -e "$LOCAL/$d" ] || CREATED="$CREATED $d"
		merge=""
		[ "$d" = titos ] && merge=apps
		# shellcheck disable=SC2086 # merge: one word or none
		KINDLE_INSTALL_FROM=$STAGE/$d sh "$STATE/titos-kindle-install.sh" "$LOCAL/$d" "$d" $merge >> "$LOG" 2>&1 ||
			fail "Installing $d failed." "Details: titos-install.log."
	done
	rm -f "$STATE/titos-kindle-install.sh"
	# What deploy and update do afterwards, with kindle-setup.sh: /mnt/us/custom, the kpm launcher.
	sh "$TITOS/scripts/post-update.sh" "$TITOS" >> "$LOG" 2>&1 || fail "Setting Titos up on the drive failed." "Details: titos-install.log."
	installed || fail "Titos isn't whole after installing." "Details: titos-install.log."
	CREATED=""
	rm -rf "$STAGE" "$DOWNLOADS"
	sh "$KIT/titos/scripts/kindle-install.sh" --gc >> "$LOG" 2>&1
	rm -rf "$KIT"
	rm -f "$ERROR_TXT"
	sync

	# Titos opens at startup: always, nothing to ask.
	# Paperwhite 12: the first time, the upstart job on the root file system (checked: read-only
	# again afterwards, or said here and in Settings > This Kindle > About).
	if [ -f "$TITOS/scripts/autostart.sh" ] && ! sh "$TITOS/scripts/autostart.sh" on >> "$LOG" 2>&1; then
		say "Titos won't open at startup (details: titos-install.log)."
		[ -e "$TITOS/rootfs-writable" ] && say "The system partition stayed writable: restart the Kindle."
	fi
	say "Titos $VERSION is installed. Opening it…"
	log "Installed Titos $VERSION build $BUILD."
	open_titos
}

run() {
	if installed; then
		# As system/applications/titos.sh: the Library's launcher returns first.
		sleep 2
		exec sh "$TITOS/titos.sh"
	fi
	install
}

# "Titos" went from the Library: Titos doesn't open at startup any more. Not if another copy of
# the entry is still there (Titos.sh copied twice, one deleted).
remove() {
	for f in "$US"/documents/Titos*.sh "$US"/documents/*/Titos*.sh; do
		[ -f "$f" ] && grep -q '^# UseHooks' "$f" && return 0
	done
	[ -f "$TITOS/scripts/autostart.sh" ] && sh "$TITOS/scripts/autostart.sh" off >> "$LOG" 2>&1
	log "Titos.sh removed from the Library: Open at startup off."
	return 0
}

case $1 in
	install) install ;;
	run) run ;;
	remove) remove ;;
	*) echo "Usage: $0 install|run|remove" >&2; exit 2 ;;
esac
