#! /bin/sh
# Install an update package (docs/titos/UPDATE.md §5): Titos and the apps on the ui crate, one
# version for the whole system. Run by titos.sh while Titos is stopped, from a copy in /tmp (it
# replaces scripts/ while it runs):
#   sh install-update.sh /var/local/titos PACKAGE.tar.gz UNPACKED_KB
#
# The package holds titos/ (with VERSION) and one folder per app (settings/, notes/…), each
# installed into the folder beside Titos' (/var/local/<app>) by kindle-install.sh, which keeps
# what it replaced in <folder>/.prev. Titos' .prev/.dirs lists the folders of this update:
# scripts/rollback.sh puts them all back. An older package, Titos' folder alone, still installs.
# Exit status 0: installed. 3: it failed and the folders installed before couldn't all be put
# back (info.log says which; their .prev is left for rollback.sh). Otherwise nothing changed:
# every folder is its old version, whole.
# While the folders are being swapped, .update-installing is in Titos' folder: cut off then
# (power lost, killed), titos.sh puts them all back when it starts, not Titos new and an app old.
set -e
TITOS=$1
PKG=$2
UNPACKED=${3:-0}
[ -d "$TITOS" ] && [ -f "$PKG" ] || { echo "Usage: $0 TITOS_DIR PACKAGE [UNPACKED_KB]" >&2; exit 2; }
ROOT=$(cd "$TITOS/.." && pwd)
STAGE=$TITOS/.update-stage
MARGIN=${KINDLE_INSTALL_MARGIN:-4096}

# The installed version's installer and rollback: the new ones replace them half-way through.
TMP=/tmp/titos-install-update.$$
rm -rf "$TMP"
mkdir -p "$TMP"
cp "$TITOS/scripts/kindle-install.sh" "$TITOS/scripts/rollback.sh" "$TMP/"
trap 'rm -rf "$TMP" "$STAGE"' EXIT

# The folders the version kept from the last update is in.
PREV_DIRS="$TITOS/.prev"
if [ -f "$TITOS/.prev/.dirs" ]; then
	while read -r d; do
		case $d in "" | titos | */* | .*) continue ;; esac
		[ -d "$ROOT/$d/.prev" ] && PREV_DIRS="$PREV_DIRS $ROOT/$d/.prev"
	done < "$TITOS/.prev/.dirs"
fi
# What deleting the folders $@ really frees, in KB. A kept file identical to the installed one is
# a hard link to it (kindle-install.sh, kindle-dedupe.sh) and frees nothing: only the files all of
# whose links are in these folders count (as Titos' own check does, update.rs `prev_kb`). `du`
# counted every file: on a nearly full /var/local the check below passed, the kept version (the
# only one to go back to) was deleted, and the package then didn't fit.
# No `stat -c` or nothing readable: 0, the update is refused rather than the kept version lost.
freed_kb() {
	find "$@" -type f -exec stat -c '%h %d:%i %b %B' {} \; 2> /dev/null |
		awk '{ links[$2] = $1; here[$2]++; kb[$2] = $3 * $4 / 1024 }
			END { for (f in links) if (here[f] >= links[f]) s += kb[f]; printf "%d\n", s }'
}

free=$(df -kP "$TITOS" | awk 'NR == 2 { print $4 }')
need=$((UNPACKED + MARGIN))
if [ "$need" -le "$free" ]; then
	# Room for this one beside the version kept from the last update: that one stays until the
	# package is unpacked whole (failing here, rollback.sh can still put it back).
	rm -rf "$STAGE"
	mkdir -p "$STAGE"
	gzip -dc "$PKG" | tar -C "$STAGE" -xf -
	# shellcheck disable=SC2086
	rm -rf $PREV_DIRS
else
	# Room only with what the last update kept: if there isn't even then, that stays and nothing
	# changes.
	# shellcheck disable=SC2086
	kept=$(freed_kb $PREV_DIRS "$STAGE")
	if [ "$need" -gt $((free + kept)) ]; then
		echo "Not enough room: the update needs ${UNPACKED} KB (+${MARGIN} KB), there are ${free} KB (+${kept} KB freed by removing the version kept from the last update)." >&2
		exit 1
	fi
	# The version kept from the last update goes: the room is for this one.
	# shellcheck disable=SC2086
	rm -rf $PREV_DIRS "$STAGE"
	mkdir -p "$STAGE"
	gzip -dc "$PKG" | tar -C "$STAGE" -xf -
fi

if ! [ -f "$STAGE/titos/VERSION" ]; then
	# Titos' folder alone (packages before the apps came with it).
	mkdir "$STAGE.titos"
	mv "$STAGE" "$STAGE.titos/titos"
	mv "$STAGE.titos" "$STAGE"
fi
APPS=""
for f in "$STAGE"/*; do
	d=${f##*/}
	[ "$d" = titos ] && continue
	case $d in *[!a-z0-9-]*) echo "Bad folder in the package: $d" >&2; exit 1 ;; esac
	[ -d "$f" ] || { echo "Not a folder in the package: $d" >&2; exit 1; }
	APPS="$APPS $d"
done

MARK=$TITOS/.update-installing
date > "$MARK"
sync
# Titos first: its .prev holds .dirs. Failing, it is its old version again (kindle-install.sh).
if ! KINDLE_INSTALL_FROM=$STAGE/titos KINDLE_INSTALL_KEEP=.prev sh "$TMP/kindle-install.sh" "$TITOS" titos apps; then
	rm -f "$MARK"
	exit 1
fi
echo titos > "$TITOS/.prev/.dirs"
for d in $APPS; do
	# Listed before it is installed: cut off once it is, rollback.sh still puts it back. A .prev
	# left there from before isn't this update's.
	rm -rf "$ROOT/$d/.prev"
	echo "$d" >> "$TITOS/.prev/.dirs"
	sync
	if ! KINDLE_INSTALL_FROM=$STAGE/$d KINDLE_INSTALL_KEEP=.prev sh "$TMP/kindle-install.sh" "$ROOT/$d" "$d"; then
		# This one is its old version again (kindle-install.sh); the ones before it too.
		echo "Installing $d failed: putting back the previous version." >&2
		if ! sh "$TMP/rollback.sh" "$TITOS" >&2; then
			# The mark stays: titos.sh tries again when it next starts.
			echo "Putting back the previous version failed: Titos and the apps may not all be the same version." >&2
			exit 3
		fi
		rm -f "$MARK"
		exit 1
	fi
done
# Not confirmed until the new Titos has drawn its home screen (it removes this file): written
# before the mark goes, so there's no moment where neither is there.
rm -f "$TITOS/.update-starts"
cp "$TITOS/VERSION" "$TITOS/.update-pending" 2> /dev/null || echo unknown > "$TITOS/.update-pending"
sync
rm -f "$MARK"
echo "Installed $(cat "$TITOS/VERSION" 2> /dev/null):${APPS:- Titos only}."
