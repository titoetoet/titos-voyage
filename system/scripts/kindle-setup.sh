#! /bin/sh
# What Titos needs outside its own folder, on /mnt/us: what `mise run kindle:install` copies
# from the computer, here from the copy every release carries (scripts/kindle/, apps/home/dist.sh).
# Run by post-update.sh (after a deploy and after every update, so these stay the version of
# Titos), and by the installer (system/install/Titos.sh). Safe to run again.
#   sh scripts/kindle-setup.sh /var/local/titos
#
# - /mnt/us/custom: custom-mode.sh (stops and starts the Amazon UI), kaf-holder.lua, the
#   progress screen (progress.sh, progress/, kindle-model.sh), titos-autostart.sh (what autostart.sh
#   calls at boot)
# - /mnt/us/Applications/Titos/titos.sh and its local kpm package: ;kpm launch titos, if kpm is there
# - /mnt/us/documents/Titos.sh: "Titos" in the Library, the way back from the Amazon UI, once
#   (deleted, it stays deleted), and not when there's one already (the install page's)
# - the Voyage's ext3 store: /mnt/us/titos-voyage/store.sh and its block in /mnt/us/emergency.sh
# It doesn't turn opening at startup on or off: that's autostart.sh, asked for.
APP=${1:-/var/local/titos}
KIT=$APP/scripts/kindle
US=${TITOS_USERSTORE:-/mnt/us}
CUSTOM=$US/custom
[ -d "$KIT" ] || { echo "No $KIT: this Titos is older than the installer." >&2; exit 1; }

# A file replaced by a new one (another inode), never written over: a script running from it
# (progress.sh's loop in the background) keeps reading the old one whole.
put() {
	cmp -s "$1" "$2" && return 0
	mkdir -p "$(dirname "$2")" &&
		cp "$1" "$2.new" && mv -f "$2.new" "$2"
}

ok=0
for f in custom-mode.sh kaf-holder.lua progress.sh kpm-app.sh titos-autostart.sh; do
	put "$KIT/$f" "$CUSTOM/$f" || ok=1
done
for f in "$KIT"/progress/*; do
	[ -f "$f" ] && { put "$f" "$CUSTOM/progress/${f##*/}" || ok=1; }
done
# Which Kindle this is, for progress.sh (the Voyage's screens and its upright `rotate`).
[ -f "$APP/scripts/kindle-model.sh" ] && { put "$APP/scripts/kindle-model.sh" "$CUSTOM/kindle-model.sh" || ok=1; }

# ;kpm launch titos, from the Amazon UI's search bar (system/kpm-app.sh).
# Not when Titos came from its KPM package (;kpm install titos): that package launches it already,
# and a local one of the same id would take its place in kpm's database.
if [ -d "$US/kmc/kpm" ] && ! [ -f "$US/kmc/kpm/packages/titos/manifest.json" ] && command -v sqlite3 > /dev/null 2>&1; then
	put "$KIT/titos-launcher.sh" "$US/Applications/Titos/titos.sh" || ok=1
	sh "$CUSTOM/kpm-app.sh" add titos Titos "$US/Applications/Titos/titos.sh" > /dev/null || echo "kpm: titos not added" >&2
fi
# "Titos" in the Library. Once: a mark in /mnt/us/custom says it was put there.
MARK=$CUSTOM/.titos-library-entry
if [ ! -e "$MARK" ] && [ -f "$KIT/library-titos.sh" ] && [ -d "$US/documents" ]; then
	have=
	for f in "$US"/documents/Titos*.sh "$US"/documents/*/Titos*.sh; do
		[ -f "$f" ] && grep -q '^# Name: Titos$' "$f" && have=1
	done
	if [ -z "$have" ]; then
		put "$KIT/library-titos.sh" "$US/documents/Titos.sh" || ok=1
	fi
	[ $ok = 0 ] && : > "$MARK"
fi
# Voyage, with Titos in the ext3 store: its script and its block in emergency.sh, this version's.
if [ -L "$APP" ] && [ -f "$APP/scripts/kv/store.sh" ]; then
	sh "$APP/scripts/kv/store.sh" hook || ok=1
fi
sync
exit $ok
