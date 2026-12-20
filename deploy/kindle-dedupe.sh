#! /bin/sh
# Runs on the Kindle (sh -s over SSH): hard-links identical fonts, libraries, hyphenation
# patterns, icons and app binaries (the ui apps share one, apps/multicall) across the app
# directories in /var/local, which is only 232 MB.
#
# Each app ships its own copy of Titos' fonts and libraries so it runs alone, ~6 MB per app.
# Deploys extract with BusyBox tar, which unlinks a file before writing it: a deploy splits the
# links of its own app, nothing else. Every *:deploy task runs this script at the end
# (mise run kindle:dedupe by hand).
#
# Safe while apps run: ln -f only swaps the directory entry, a mapped inode stays alive until
# the process exits. Files are compared byte for byte (cmp), never by name alone.

cd /var/local || exit 1
# Titos first: its copy is the one the others link to.
DIRS="titos"
for d in */; do
	d=${d%/}
	[ "$d" = titos ] && continue
	[ -d "$d/libs" ] || [ -d "$d/fonts" ] || [ -d "$d/icons" ] || continue
	DIRS="$DIRS $d"
done

before=$(df -k /var/local | awk 'NR==2 {print $4}')
linked=0
for d in $DIRS; do
	for sub in fonts libs hyphenation-patterns icons; do
		[ -d "$d/$sub" ] || continue
		find "$d/$sub" -type f | while read -r f; do
			rel=${f#"$d"/}
			for c in $DIRS; do
				[ "$c" = "$d" ] && break
				o="$c/$rel"
				[ -f "$o" ] || continue
				[ "$o" -ef "$f" ] && break
				# Different content (another version): try the next app's copy.
				cmp -s "$o" "$f" || continue
				ln -f "$o" "$f" && echo "$f"
				break
			done
		done
	done
	# The apps on the ui crate share one binary (apps/multicall), shipped as <app>/<app>.
	f="$d/$d"
	[ "$d" = titos ] || [ ! -f "$f" ] || for c in $DIRS; do
		[ "$c" = "$d" ] && break
		[ "$c" = titos ] && continue
		o="$c/$c"
		[ -f "$o" ] || continue
		[ "$o" -ef "$f" ] && break
		cmp -s "$o" "$f" || continue
		ln -f "$o" "$f" && echo "$f"
		break
	done
done > /var/tmp/dedupe.list
linked=$(wc -l < /var/tmp/dedupe.list)
rm -f /var/tmp/dedupe.list
after=$(df -k /var/local | awk 'NR==2 {print $4}')
echo "dedupe: $linked files linked, $(( (after - before) / 1024 )) MB freed, $(( after / 1024 )) MB free on /var/local"
