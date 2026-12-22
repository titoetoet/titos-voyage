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
#   sh installer.sh purge     take Titos off the Kindle: its folders in /var/local, what it put on
#                             /mnt/us, opening at startup; the notes and settings are saved first
#                             in /mnt/us/titos-uninstall-<date>.tar.gz, the books stay. Also what
#                             `run` does when a file named TITOS_UNINSTALL is on the drive
#
# Never leaves half a Titos: everything is checked (the Kindle, the room, the download's size and
# sha256, its build) before anything is installed (but the ext3 store, made for it and kept for
# the next try), each folder is installed whole by the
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
# How a request to open at startup went (titos.sh writes it).
STARTUP_TXT="$US/documents/Titos - open at startup.txt"
LOCK=$STATE/titos-installer.lock
# Asked for on the drive: Titos removed (purge) by the next tap on "Titos" in the Library, or by
# ;kpm uninstall titos. How it went is in the Library.
UNINSTALL_FLAG=$US/TITOS_UNINSTALL
UNINSTALL_TXT="$US/documents/Titos - uninstall.txt"
# titos.sh's loop (its pid): Titos or one of its apps is running.
LOOP_LOCK=${TITOS_LOOP_LOCK:-/tmp/titos-loop.lock}
FBINK=$US/libkh/bin/fbink
# tar, df and initctl (the tests' can fail, say there's no room, or stand for the Amazon UI's).
TAR=${TITOS_TAR:-tar}
GZIP_BIN=${TITOS_GZIP:-gzip}
DF=${TITOS_DF:-df}
INITCTL=${TITOS_INITCTL:-initctl}
# Room kept besides the package (KB), as kindle-install.sh does.
MARGIN=8192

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

# Takes a folder of Titos' in /var/local away; exit status 1: something of it is left. On the
# Voyage it is a link into the ext3 store (system/kv/store.sh): what the folder holds goes, not
# just the link (the store's next mount would put that back, and Titos with it); the empty folder
# and its link stay, for the next install.
take_away() {
	if [ -L "$1" ]; then
		rm -rf "${1:?}"/* "$1"/.[!.]* "$1"/..?*
		[ -z "$(ls -A "$1/" 2> /dev/null)" ]
	else
		rm -rf "${1:?}"
		! [ -e "$1" ]
	fi
}

# A folder in /var/local, made if it isn't there: the one in the store when it is a link into it.
make_dir() {
	if [ -L "$1" ] && ! [ -e "$1" ]; then
		mkdir -p "${1%/*}/$(readlink "$1")"
	else
		mkdir -p "$1"
	fi
}

# --- The ext3 store. The Voyage's /var/local has some 20 MB free, Titos takes 57: Titos and its
# apps go in an ext3 image on the drive, mounted at /var/local/titos-store, /var/local/<app>
# links into it (the release's scripts/kv/store.sh; docs/kv/PORT.md §9). Made here, once.
STORE=$LOCAL/titos-store
STORE_IMG=$US/titos-voyage/titos.ext3
STORE_MB=${TITOS_STORE_MB:-320}
STORE_KIT=$STATE/titos-store-kit
# This run mounted it: taken off again if the install fails (mounted, the cable is no drive).
STORE_MOUNTED=
make_store() {
	rm -rf "$STORE_KIT"
	mkdir -p "$STORE_KIT" || fail "Can't write to $STATE."
	"$GZIP_BIN" -dc "$PKG" | "$TAR" -C "$STORE_KIT" -xf - titos/scripts/kv/store.sh titos/scripts/kv/emergency.sh 2>> "$LOG"
	STORE_SH=$STORE_KIT/titos/scripts/kv/store.sh
	[ -f "$STORE_SH" ] || fail "The latest release can't be installed on a Voyage that never had Titos." "It's older than this installer: try again after the next release."
	if ! [ -f "$STORE_IMG" ]; then
		say "Making room for Titos on the drive ($STORE_MB MB, a few minutes)…"
		sh "$STORE_SH" create "$STORE_MB" >> "$LOG" 2>&1 || fail "Titos' storage couldn't be made on the drive." "Details: titos-install.log, and titos-store.log in $LOCAL."
	fi
	[ "$(sh "$STORE_SH" status 2> /dev/null | head -n 1)" = mounted ] || STORE_MOUNTED=1
	sh "$STORE_SH" mount >> "$LOG" 2>&1 || fail "Titos' storage couldn't be opened." "Restart the Kindle, then tap \"Titos\" in the Library to try again."
	need=$((UNPACKED + MARGIN))
	have=$(free_kb "$STORE")
	[ "${have:-0}" -ge "$need" ] || fail "Not enough room in Titos' storage: $((need / 1024)) MB are needed, $((${have:-0} / 1024)) MB are free."
}

CREATED=""
cleanup() {
	take_away "$STAGE"
	# Folders this run created and didn't finish: gone, so the next try starts clean.
	for d in $CREATED; do take_away "$LOCAL/$d"; done
	CREATED=""
	[ -n "$STORE_MOUNTED" ] && sh "$STORE_SH" umount >> "$LOG" 2>&1
	STORE_MOUNTED=
	rm -rf "$STORE_KIT"
	rm -rf "$LOCK"
}

# The release for this Kindle: the Voyage only, whose package is named oasis2 (soft-float,
# Cortex-A9 baseline; the name is what the Titos already installed ask for). This repository
# makes no other. A serial starting with B or 9 has its device code in characters 3 and 4, with
# the same codes as crates/graphics/src/device.rs and system/scripts/kindle-model.sh
# (tools/test-installer.sh checks they agree). Refused: any other Kindle, and a hard-float
# firmware (there is none for the Voyage).
platform() {
	usid=$(head -c 16 "$USID" 2> /dev/null)
	case $usid in
		B* | 9*) ;;
		*) return 1 ;;
	esac
	case $(printf %s "$usid" | cut -c 3-4 | tr a-f A-F) in
		13 | 54 | 2A | 4F | 52 | 53) ;;
		*) return 1 ;;
	esac
	[ -e "$LIB/ld-linux-armhf.so.3" ] && [ ! -e "$LIB/ld-linux.so.3" ] && return 1
	echo oasis2
}

# The store is there but not mounted (tapped before the boot had, or it failed then): mounted, so
# that a Titos in it is found, not downloaded again.
wake_store() {
	if [ -L "$TITOS" ] && ! [ -e "$TITOS" ] && [ -f "$STORE_IMG" ] && [ -f "$US/titos-voyage/store.sh" ]; then
		sh "$US/titos-voyage/store.sh" mount >> "$LOG" 2>&1
	fi
}

installed() {
	[ -f "$TITOS/titos.sh" ] && [ -f "$TITOS/VERSION" ] && [ -x "$TITOS/titos" ]
}

free_kb() {
	"$DF" -kP "$1" 2> /dev/null | awk 'NR == 2 { print $4 }'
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

# HTTPS only, redirects too (GitHub's go to another host): the manifest's sha256 is all that
# vouches for the package (no signature is checked here yet, docs/titos/INSTALL.md §4), so
# neither may come over a connection anyone on the Wi-Fi can rewrite.
HTTPS_ONLY="--proto =https --proto-redir =https"
fetch() {
	# shellcheck disable=SC2086 # HTTPS_ONLY: four words
	curl -fsSL --connect-timeout 20 --max-time 60 $HTTPS_ONLY "$1" -o "$2"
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

	PLATFORM=$(platform) || fail "This Kindle isn't one Titos runs on." "This Titos is for the Kindle Voyage only."

	wake_store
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

	case $RELEASES in
		https://*) ;;
		*) fail "The address of Titos' releases isn't https." ;;
	esac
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
		https://*) ;;
		*://*) fail "The release's manifest names a download that isn't https." ;;
		*/* | *[!A-Za-z0-9._-]*) fail "The release's manifest isn't readable." ;;
		*) URL=${RELEASES%/}/$URL ;;
	esac
	log "Titos $VERSION build $BUILD, $PLATFORM: $URL ($SIZE bytes, $UNPACKED KB unpacked)"

	# In the store: always, on a real Voyage.
	in_store=
	need=$((UNPACKED + MARGIN))
	have=$(free_kb "$LOCAL")
	if [ -L "$TITOS" ] || [ -f "$STORE_IMG" ] || [ "${have:-0}" -lt "$need" ]; then in_store=1; fi
	need=$((SIZE / 1024 + MARGIN))
	[ -z "$in_store" ] || [ -f "$STORE_IMG" ] || need=$((need + STORE_MB * 1024))
	have=$(free_kb "$US")
	[ "${have:-0}" -ge "$need" ] || fail "Not enough room on the Kindle: $((need / 1024)) MB are needed, $((${have:-0} / 1024)) MB are free." "Remove a few books, then try again."

	PKG=$DOWNLOADS/titos-$BUILD-$PLATFORM.tar.gz
	# Another build's leftovers.
	for f in "$DOWNLOADS"/titos-*; do
		case $f in "$PKG" | "$PKG.part") ;; *) rm -f "$f" ;; esac
	done
	if ! [ -f "$PKG" ] || [ "$(sha256 "$PKG")" != "$SHA" ]; then
		rm -f "$PKG"
		say "Downloading Titos $VERSION ($((SIZE / 1048576)) MB)…"
		# shellcheck disable=SC2086 # HTTPS_ONLY: four words
		curl -fsSL -C - --retry 3 --connect-timeout 30 --speed-limit 1024 --speed-time 60 \
			$HTTPS_ONLY --max-filesize "$SIZE" -o "$PKG.part" "$URL" 2>> "$LOG" &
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

	[ -z "$in_store" ] || make_store
	say "Unpacking…"
	take_away "$STAGE"
	make_dir "$STAGE" || fail "Can't write to $LOCAL."
	gzip -dc "$PKG" | tar -C "$STAGE" -xf - 2>> "$LOG" || fail "The package didn't unpack." "Is there room in $LOCAL?"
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
		if ! [ -e "$LOCAL/$d" ]; then
			CREATED="$CREATED $d"
			make_dir "$LOCAL/$d" || fail "Can't write to $LOCAL."
		fi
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
	if [ -n "$in_store" ]; then
		# Mounted at each start from now on; without it, no Titos after a restart.
		sh "$STORE_SH" hook >> "$LOG" 2>&1 || fail "Setting Titos' storage up for the next start failed." "Details: titos-install.log."
	fi
	CREATED=""
	STORE_MOUNTED=
	rm -rf "$STORE_KIT"
	take_away "$STAGE"
	rm -rf "$DOWNLOADS"
	rm -f "$ERROR_TXT"
	sync

	# Opening at startup: on, nothing to ask (a block in /mnt/us/emergency.sh).
	if [ -f "$TITOS/scripts/autostart.sh" ] && ! sh "$TITOS/scripts/autostart.sh" on >> "$LOG" 2>&1; then
		say "Titos won't open at startup (details: titos-install.log)."
	fi
	say "Titos $VERSION is installed. Opening it…"
	log "Installed Titos $VERSION build $BUILD."
	open_titos
}

run() {
	# Asked for on the drive: Titos removed (purge), not opened.
	if [ -e "$UNINSTALL_FLAG" ]; then
		purge
		return
	fi
	wake_store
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

# --- purge: Titos taken off the Kindle.
#
# What is the user's in /var/local, saved first: the same as Settings > System > Back up my data
# saves from there (apps/settings/src/backup.rs, SOURCES; tools/test-installer.sh checks the two
# lists agree), and every app's <app>/<app>.prefs. Not titos/ai.toml (an API key), as there: said
# in the Library page.
# SAVED-BEGIN
SAVED="titos/titos.toml
titos/reading-stats.json
titos/vocabulary.json
titos/power.conf
titos/adblock.toml
titos/feeds/feeds.toml
titos/feeds/items.json
notes/data
calendar/data
audiobooks/library.json
calculator/history.txt
sudoku/sudoku.state"
# SAVED-END

# Stops the purge with a reason: on the screen and in the Library. $3 "keep": the request (the
# file on the drive) stays for the next try.
PURGE_HEAD="Titos wasn't removed:"
purge_stop() {
	say "$PURGE_HEAD"
	say "$1"
	[ -n "$2" ] && say "$2"
	log "PURGE STOPPED: $1 $2"
	{
		echo "$PURGE_HEAD"
		echo
		echo "$1"
		[ -n "$2" ] && echo "$2"
		echo
		echo "Details: titos-install.log on the Kindle's drive."
	} > "$UNINSTALL_TXT.new" 2> /dev/null && mv -f "$UNINSTALL_TXT.new" "$UNINSTALL_TXT"
	# Nothing was removed (or DATA is empty): the data is still in /var/local, and the file it was
	# saved in would only be one more on the drive at each try.
	[ -n "$DATA" ] && rm -f "$DATA.part" "$DATA"
	rm -f "$STATE/titos-purge.list" "$STATE/titos-purge.failed"
	[ "$3" = keep ] || purge_asked_done
	rm -rf "$LOCK"
	exit 1
}

# The request on the drive, a file or an empty folder: answered.
purge_asked_done() {
	[ -e "$UNINSTALL_FLAG" ] || return 0
	rm -f "$UNINSTALL_FLAG" 2> /dev/null || rmdir "$UNINSTALL_FLAG" 2> /dev/null
}

# The apps that came with Titos: the names of their folders beside Titos' (scripts/app-conf/ of
# the installed release, and the folders its last update installed).
purge_apps() {
	{
		for conf in "$TITOS"/scripts/app-conf/*.conf; do
			[ -f "$conf" ] || continue
			id=${conf##*/}
			echo "${id%.conf}"
		done
		[ -f "$TITOS/.prev/.dirs" ] && sed 's|.*/||' "$TITOS/.prev/.dirs"
	} | grep -v -e '[^a-z0-9-]' -e '^titos$' -e '^$' | sort -u
}

# Everything of Titos' goes: its folder and its apps' in /var/local (with the version an update
# kept), what it put on /mnt/us (custom/, its launchers, its Library entries), opening at startup
# (the Paperwhite 12's upstart job too). The user's data from /var/local is saved first in
# /mnt/us/titos-uninstall-<date>.tar.gz (paths from /, as Settings' backups), read back before
# anything is removed. The books, their highlights and positions, the flashcards and the backups
# on /mnt/us are not touched. Nothing is removed unless: Titos isn't running, the Amazon UI is,
# the data is saved, and opening at startup is off for good (Paperwhite 12: on the charger).
purge() {
	take_lock
	trap 'rm -rf "$LOCK"; exit 1' INT TERM
	clear_screen
	say "Removing Titos"
	log "--- purge"
	DATA=
	if ! [ -d "$TITOS" ] || [ -z "$(ls -A "$TITOS/" 2> /dev/null)" ]; then
		log "No $TITOS: nothing to remove."
		say "Titos isn't installed."
		purge_asked_done
		rm -rf "$LOCK"
		return 0
	fi

	# Not from under a running Titos, nor with the Amazon UI stopped: nothing would be left to show.
	other=$(cat "$LOOP_LOCK/pid" 2> /dev/null)
	if pidof titos > /dev/null 2>&1 || { [ -n "$other" ] && grep -q 'titos\.sh' "/proc/$other/cmdline" 2> /dev/null; }; then
		purge_stop "Titos is running." "Go back to the Amazon UI first (Titos' menu), then try again."
	fi
	if command -v "$INITCTL" > /dev/null 2>&1 && ! "$INITCTL" status lab126_gui 2> /dev/null | grep -q 'start/'; then
		purge_stop "The Amazon UI isn't running." "Restart the Kindle, then try again."
	fi

	# The user's data, in one file on the drive.
	base=${LOCAL%/var/local}
	[ "$base/var/local" = "$LOCAL" ] || purge_stop "Titos isn't in /var/local ($LOCAL)."
	list=""
	for p in $SAVED; do
		[ -e "$LOCAL/$p" ] && list="$list var/local/$p"
	done
	for f in "$LOCAL"/*/*.prefs; do
		[ -f "$f" ] || continue
		d=${f%/*}
		d=${d##*/}
		[ "${f##*/}" = "$d.prefs" ] || continue
		case $d in *[!a-z0-9-]*) continue ;; esac
		list="$list var/local/$d/$d.prefs"
	done
	if [ -n "$list" ]; then
		say "Saving your notes and settings…"
		# shellcheck disable=SC2086 # list: paths without spaces
		need=$(($(cd "${base:-/}" && du -sk $list 2> /dev/null | awk '{ s += $1 } END { print s + 0 }') + MARGIN))
		have=$(free_kb "$US")
		[ "${have:-0}" -ge "$need" ] || purge_stop "Not enough room on the Kindle to save your data: $((need / 1024)) MB are needed, $((${have:-0} / 1024)) MB are free." "Remove a few books, then try again."
		DATA=$US/titos-uninstall-$(date +%Y%m%d-%H%M%S).tar.gz
		# tar to gzip, and back through gzip -dc, as everywhere else on the Kindle (not tar's own
		# -z, which nothing else there relies on). tar's failure, hidden by the pipe: a file.
		rm -f "$STATE/titos-purge.failed"
		# shellcheck disable=SC2086
		{ "$TAR" -C "${base:-/}" -cf - $list 2>> "$LOG" || echo tar > "$STATE/titos-purge.failed"; } | "$GZIP_BIN" > "$DATA.part" 2>> "$LOG"
		# shellcheck disable=SC2181 # the pipe's status, then tar's
		if [ $? != 0 ] || [ -e "$STATE/titos-purge.failed" ]; then
			purge_stop "Your data couldn't be saved to the Kindle's drive."
		fi
		# Read back: the gzip file whole first (in the pipe below only tar's status counts, and a
		# file cut short can still list), then every path asked for, and as many files as there are.
		"$GZIP_BIN" -t "$DATA.part" 2>> "$LOG" || purge_stop "The file your data was saved in is damaged (gzip)."
		"$GZIP_BIN" -dc "$DATA.part" 2>> "$LOG" | "$TAR" -tf - > "$STATE/titos-purge.list" 2>> "$LOG" || purge_stop "The file your data was saved in can't be read back."
		for p in $list; do
			grep -qFx -e "$p" -e "$p/" "$STATE/titos-purge.list" || purge_stop "The file your data was saved in is missing $p."
		done
		# shellcheck disable=SC2086
		files=$(cd "${base:-/}" && find $list ! -type d | wc -l)
		saved=$(grep -vc '/$' "$STATE/titos-purge.list")
		[ "$files" -eq "$saved" ] || purge_stop "The file your data was saved in has $saved files, not $files."
		rm -f "$STATE/titos-purge.list"
		mv -f "$DATA.part" "$DATA" || purge_stop "Your data couldn't be saved to the Kindle's drive."
		sync
		log "Saved $saved files to $DATA."
	fi

	# Opening at startup off for good, while autostart.sh is still there. Paperwhite 12: the job
	# comes off the root file system, on the charger only (exit status 3: asked again later).
	if [ -f "$TITOS/scripts/autostart.sh" ]; then
		sh "$TITOS/scripts/autostart.sh" purge >> "$LOG" 2>&1
		case $? in
			0) ;;
			3) purge_stop "The Kindle has to be on its charger (or charged to 30 %) for this." "Plug it in, then try again. Nothing was removed." keep ;;
			*)
				[ -e "$TITOS/rootfs-writable" ] && purge_stop "The system partition stayed writable: restart the Kindle now." "Nothing was removed. Try again after the restart."
				purge_stop "Opening at startup couldn't be turned off." "Nothing was removed." ;;
		esac
	fi

	say "Removing…"
	apps=$(purge_apps)
	# The store's script, kept for the end: it goes with Titos' folder.
	rm -f "$STATE/titos-store.sh"
	if [ -L "$TITOS" ] && [ -f "$TITOS/scripts/kv/store.sh" ]; then cp "$TITOS/scripts/kv/store.sh" "$STATE/titos-store.sh"; fi
	# On /mnt/us: the apps' launchers for the Amazon UI, then Titos' own and what it keeps in custom/.
	for id in $apps; do
		kpm=$(sed -n 's/^KPM="\{0,1\}\([A-Za-z0-9 _-]*\)"\{0,1\} *$/\1/p' "$TITOS/scripts/app-conf/$id.conf" 2> /dev/null | head -n 1)
		[ -n "$kpm" ] || continue
		# Its local kpm package (system/kpm-app.sh, which knows /mnt/us only).
		[ "$US" = /mnt/us ] && [ -f "$US/custom/kpm-app.sh" ] && [ -d "$US/kmc/kpm" ] && sh "$US/custom/kpm-app.sh" remove "$id" >> "$LOG" 2>&1
		rm -f "$US/Applications/$kpm/$id.sh"
		rmdir "$US/Applications/$kpm" 2> /dev/null
	done
	# Not the package ;kpm install titos made: kpm removes that one itself.
	if [ "$US" = /mnt/us ] && [ -f "$US/custom/kpm-app.sh" ] && [ -d "$US/kmc/kpm" ] && ! [ -f "$US/kmc/kpm/packages/titos/manifest.json" ]; then
		sh "$US/custom/kpm-app.sh" remove titos >> "$LOG" 2>&1
	fi
	rm -f "$US/Applications/Titos/titos.sh"
	rmdir "$US/Applications/Titos" 2> /dev/null
	# (custom-mode.log: custom-mode.sh's own, written at each trip to and from the Amazon UI.)
	# (kindle-model.sh, progress.times: progress.sh's.)
	for f in custom-mode.sh kaf-holder.lua progress.sh kpm-app.sh titos-autostart.sh kindle-model.sh progress.times .titos-library-entry custom-mode.log; do
		rm -f "$US/custom/$f"
	done
	if [ -d "$US/custom/progress" ]; then
		rm -f "$US/custom/progress/"*
		rmdir "$US/custom/progress" 2> /dev/null
	fi
	# Only when nothing of anyone else's is in it.
	rmdir "$US/custom" 2> /dev/null
	for f in "$US"/documents/Titos*.sh "$US"/documents/*/Titos*.sh; do
		[ -f "$f" ] && grep -q '^# Name: Titos$' "$f" && rm -f "$f"
	done
	rm -f "$ERROR_TXT" "$STARTUP_TXT"
	rm -rf "$DOWNLOADS"

	# In /var/local: the apps' folders (each known by its program, <app>/<app>), then Titos'.
	left=""
	for id in $apps; do
		[ -d "$LOCAL/$id" ] || continue
		if [ -f "$LOCAL/$id/$id" ]; then
			take_away "$LOCAL/$id" || left="$left $id"
		else
			log "$LOCAL/$id isn't an app of Titos' (no $id/$id): left."
		fi
	done
	take_away "$STAGE"
	take_away "$TITOS" || left="$left titos"
	sync
	if [ -n "$left" ]; then
		PURGE_HEAD="Titos was only partly removed:"
		DATA=
		purge_stop "These folders in $LOCAL couldn't be removed:$left." "Restart the Kindle, then try again."
	fi
	# The empty store: unmounted, its image and its block in emergency.sh gone, the cable a drive
	# again. Kept if anything else is in it.
	if [ -f "$STATE/titos-store.sh" ]; then
		sh "$STATE/titos-store.sh" remove >> "$LOG" 2>&1 || log "The store stays."
		rm -f "$STATE/titos-store.sh"
	fi

	{
		echo "Titos was removed from this Kindle."
		echo
		if [ -n "$DATA" ]; then
			echo "Your notes, calendar, reading statistics and settings were saved in ${DATA##*/}, at the top of the Kindle's drive. Copy it to a computer if you want to keep it. Nothing puts it back by itself yet: after installing Titos again, its files go back to the folders named in it."
			echo "Not saved: the AI key (ai.toml). Enter it again in Settings if you install Titos again."
		else
			echo "There were no notes or settings to save."
		fi
		echo "The books, their highlights and positions, and the flashcards on the drive were not touched."
		[ -L "$TITOS" ] && echo "Titos' storage, the folder titos-voyage on the drive, is still there (docs/kv/PORT.md)."
		echo
		echo "You can delete this page."
	} > "$UNINSTALL_TXT.new" 2> /dev/null && mv -f "$UNINSTALL_TXT.new" "$UNINSTALL_TXT"
	purge_asked_done
	say "Titos was removed."
	[ -n "$DATA" ] && say "Your data: ${DATA##*/} on the drive."
	log "Purged."
	rm -rf "$LOCK"
	return 0
}

case $1 in
	install) install ;;
	run) run ;;
	remove) remove ;;
	purge) purge ;;
	*) echo "Usage: $0 install|run|remove|purge" >&2; exit 2 ;;
esac
