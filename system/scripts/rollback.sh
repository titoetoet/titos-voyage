#! /bin/sh
# Put back the version an update replaced (docs/titos/UPDATE.md §5.4): Titos and the apps that came
# with it. kindle-install.sh (KINDLE_INSTALL_KEEP=.prev) kept each folder's old items in
# <folder>/.prev, its .items listing "o ITEM" (the old one is in .prev) and "n ITEM" (new in the
# update: removed); Titos' .prev/.dirs lists the folders (beside Titos') of that update.
# Neither Titos nor those apps may be running.
#   sh scripts/rollback.sh /var/local/titos
# Safe to run again after being cut off: an item already put back is no longer in .prev.
# Exit status 1: nothing to put back (no .prev), or another deploy is running.
set -e
APP=${1:-/var/local/titos}
ROOT=$(cd "$APP/.." && pwd)

[ -f "$APP/.prev/.items" ] || { echo "No previous version in $APP/.prev." >&2; exit 1; }

exec 9> /tmp/kindle-deploy.lock
flock -n 9 || { echo "Another deploy is running on the Kindle: try again later." >&2; exit 1; }

# One folder's old items back, then its .prev gone.
put_back() {
	dir=$1
	keep=$dir/.prev
	[ -f "$keep/.items" ] || return 0
	while read -r kind p; do
		[ -n "$p" ] || continue
		case $p in /* | *..*) echo "Bad item: $p" >&2; exit 1 ;; esac
		case $kind in
			o)
				# Already put back when the old one is gone from .prev.
				if [ -e "$keep/$p" ] || [ -L "$keep/$p" ]; then
					rm -rf "${dir:?}/$p"
					mkdir -p "$(dirname "$dir/$p")"
					mv "$keep/$p" "$dir/$p"
				fi ;;
			n) rm -rf "${dir:?}/$p" ;;
		esac
	done < "$keep/.items"
	sync
	rm -rf "$keep"
}

# The apps first: Titos' .prev, with .dirs, goes last (run again, it still knows them).
if [ -f "$APP/.prev/.dirs" ]; then
	while read -r d; do
		case $d in "" | titos | */* | .*) continue ;; esac
		put_back "$ROOT/$d"
	done < "$APP/.prev/.dirs"
fi
put_back "$APP"
rm -f "$APP/.update-pending" "$APP/.update-starts"
echo "Put back the previous version ($(cat "$APP/VERSION" 2> /dev/null || echo "older than VERSION files"))."
