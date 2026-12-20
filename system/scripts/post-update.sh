#! /bin/sh
# Runs on the Kindle after a new Titos is installed, by `mise run titos:deploy` and by an update
# (titos.sh, docs/titos/UPDATE.md §5.1): removes what older Titos left and this one no longer uses.
# Safe to run again.
#   sh scripts/post-update.sh /var/local/titos
APP=${1:-/var/local/titos}
cd "$APP" || exit 1

# Primitive Browser's launcher (Titos opens web pages itself now: Reader, Full page).
rm -f apps/browser.sh
# Plato's JSON keyboard layouts (the keyboard is ui::kbd now).
rm -rf keyboard-layouts

# The apps an update brought (deploy/titos-release.sh): what deploy/app-deploy.sh does for each
# from the computer, from their contrib/app.conf copied to scripts/app-conf/<app>.conf. Titos'
# Applications menu entries (TITOS_APP) came in apps/ already.
ROOT=$(cd .. && pwd)
for conf in scripts/app-conf/*.conf ; do
	[ -f "$conf" ] || continue
	id=${conf##*/}
	id=${id%.conf}
	(
		KPM='' CLEANUP='' CLEANUP_TITOS=''
		# shellcheck disable=SC1090
		. "./$conf"
		for p in $CLEANUP ; do rm -rf "${ROOT:?}/$id/$p" ; done
		for p in $CLEANUP_TITOS ; do rm -f "./$p" ; done
		# The Amazon UI's way in: a local kpm package (system/kpm-app.sh); kpm may not be there.
		if [ -n "$KPM" ] && [ -f "scripts/kpm/$id.sh" ] && [ -d /mnt/us/kmc/kpm ] ; then
			mkdir -p /mnt/us/custom "/mnt/us/Applications/$KPM"
			rm -f "/mnt/us/documents/$KPM.sh"
			cp scripts/kpm-app.sh /mnt/us/custom/kpm-app.sh
			cp "scripts/kpm/$id.sh" "/mnt/us/Applications/$KPM/$id.sh"
			sh /mnt/us/custom/kpm-app.sh add "$id" "$KPM" "/mnt/us/Applications/$KPM/$id.sh" > /dev/null || echo "kpm: $id not added"
		fi
	)
done
# What Titos needs on /mnt/us (custom-mode.sh, the progress screen, the boot script, the kpm
# launcher), the version of this Titos (scripts/kindle-setup.sh).
[ -f scripts/kindle-setup.sh ] && sh scripts/kindle-setup.sh "$APP"
exit 0
