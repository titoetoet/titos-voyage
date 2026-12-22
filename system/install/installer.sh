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
# Paperwhite 12: how to have Titos open at startup (titos.sh writes there how it went).
STARTUP_NAME="Titos - open at startup"
STARTUP_TXT="$US/documents/$STARTUP_NAME.txt"
LOCK=$STATE/titos-installer.lock
# Asked for on the drive: Titos removed (purge) by the next tap on "Titos" in the Library, or by
# ;kpm uninstall titos. How it went is in the Library.
UNINSTALL_FLAG=$US/TITOS_UNINSTALL
UNINSTALL_TXT="$US/documents/Titos - uninstall.txt"
# titos.sh's loop (its pid): Titos or one of its apps is running.
LOOP_LOCK=${TITOS_LOOP_LOCK:-/tmp/titos-loop.lock}
FBINK=$US/libkh/bin/fbink
# tar and df (the tests' can fail, or say there's no room).
TAR=${TITOS_TAR:-tar}
GZIP_BIN=${TITOS_GZIP:-gzip}
DF=${TITOS_DF:-df}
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

CREATED=""
cleanup() {
	rm -rf "$STAGE"
	# Folders this run created and didn't finish: gone, so the next try starts clean.
	for d in $CREATED; do rm -rf "${LOCAL:?}/$d"; done
	CREATED=""
	rm -rf "$LOCK"
}

# The release for this Kindle: oasis2 (soft-float, Cortex-A9 baseline: Oasis 2, Voyage) or oasis3
# (hard-float: Oasis 3, Paperwhite 12).
# The model first, from the device codes, with the same rules and codes as
# crates/graphics/src/device.rs and system/scripts/kindle-model.sh (tools/test-installer.sh checks
# they agree): a serial starting with B or 9 has its code in characters 3 and 4 (the Voyage), the
# others in characters 4 to 6. Told apart first: characters 4 to 6 of a Voyage's serial can be a
# Paperwhite 12's code. Unknown: refused.
# Then the firmware's float ABI decides, whatever the model (an Oasis 3 on a firmware older than
# 5.16.3 is soft-float; an Oasis 2 updated past 5.16.2 would be hard-float): its dynamic loader.
# No loader found (the tests, on a PC): the model's usual one. The Voyage only ever takes oasis2
# (the hard-float build isn't made for its Cortex-A9).
platform() {
	usid=$(head -c 16 "$USID" 2> /dev/null)
	usual=
	case $usid in
		B* | 9*)
			case $(printf %s "$usid" | cut -c 3-4 | tr a-f A-F) in
				13 | 54 | 2A | 4F | 52 | 53) usual=voyage ;;
			esac ;;
		?????*)
			case $(printf %s "$usid" | cut -c 4-6) in
				0LM | 0LN | 0LP | 0LQ | 0P1 | 0P2 | 0P6 | 0P7 | 0P8 | 0S1 | 0S2 | 0S3 | 0S4 | 0S7 | 0SA) usual=oasis2 ;;
				11L | 0WQ | 0WP | 0WN | 0WM | 0WL) usual=oasis3 ;;
				33W | 33X | 346 | 349 | 3H3 | 3H5 | 3H8 | 3HA | 3J5 | 3JS) usual=oasis3 ;;
			esac ;;
	esac
	[ -n "$usual" ] || return 1
	if [ "$usual" = voyage ]; then
		[ -e "$LIB/ld-linux-armhf.so.3" ] && [ ! -e "$LIB/ld-linux.so.3" ] && return 1
		echo oasis2
	elif [ -e "$LIB/ld-linux-armhf.so.3" ]; then
		echo oasis3
	elif [ -e "$LIB/ld-linux.so.3" ]; then
		echo oasis2
	else
		echo "$usual"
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

	PLATFORM=$(platform) || fail "This Kindle isn't one Titos runs on." "Titos runs on the Kindle Oasis 2, Oasis 3, Paperwhite 12 and Voyage."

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

	need=$((SIZE / 1024 + MARGIN))
	have=$(free_kb "$US")
	[ "${have:-0}" -ge "$need" ] || fail "Not enough room on the Kindle: $((need / 1024)) MB are needed, $((${have:-0} / 1024)) MB are free." "Remove a few books, then try again."
	need=$((UNPACKED + MARGIN))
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

	say "Unpacking…"
	rm -rf "$STAGE"
	mkdir -p "$STAGE" || fail "Can't write to $LOCAL."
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
	rm -f "$ERROR_TXT"
	sync

	# Opening at startup. Oasis 2, Oasis 3, Voyage: on, nothing to ask (a block in /mnt/us/emergency.sh).
	# Paperwhite 12: not turned on here. There it takes a job written on the root file system,
	# and a Paperwhite whose root file system is damaged can't be recovered (docs/pw12/PORT.md
	# §8): only when asked for, with TITOS_AUTOSTART_ON on the drive (titos.sh), said in the
	# Library. Titos opens from the Library.
	model=
	# shellcheck disable=SC1091
	[ -f "$TITOS/scripts/kindle-model.sh" ] && model=$(. "$TITOS/scripts/kindle-model.sh" && kindle_model "$USID")
	case $model in
		koa2 | koa3 | kv)
			if [ -f "$TITOS/scripts/autostart.sh" ] && ! sh "$TITOS/scripts/autostart.sh" on >> "$LOG" 2>&1; then
				say "Titos won't open at startup (details: titos-install.log)."
			fi ;;
		*)
			log "Open at startup left off (${model:-unknown model}): the root file system isn't written unasked."
			say "To open Titos: \"Titos\" in the Library."
			say "At startup: see \"$STARTUP_NAME\" there."
			{
				echo "Titos on the Kindle Paperwhite"
				echo
				echo "Titos is installed. Open it with \"Titos\" in the Library, or by typing ;kpm launch titos in the search bar."
				echo
				echo "It doesn't open by itself when the Kindle starts. To have it do so:"
				echo "1. Plug the Kindle into its charger, or have its battery at 30 % or more."
				echo "2. Connect it to a computer and make an empty file (or folder) named TITOS_AUTOSTART_ON at the top of the Kindle's drive, beside \"documents\"."
				echo "3. Open Titos from the Library. The file goes once it's done, and this page says how it went."
				echo
				echo "This writes one small file on the Kindle's system partition, once. A Paperwhite whose system partition gets damaged can't be repaired, which is why Titos doesn't do it without being asked."
				echo
				echo "To turn it off again: the same with a file named TITOS_AUTOSTART_OFF. A file named DISABLE_LAUNCHER there keeps Titos from starting at all."
			} > "$STARTUP_TXT.new" 2> /dev/null && mv -f "$STARTUP_TXT.new" "$STARTUP_TXT" ;;
	esac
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
	if command -v initctl > /dev/null 2>&1 && ! initctl status lab126_gui 2> /dev/null | grep -q 'start/'; then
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
		[ -L "$TITOS" ] && echo "Titos' storage, the folder titos-voyage on the drive, is empty now but still there (docs/kv/PORT.md)."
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
