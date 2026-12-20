#! /bin/sh
# Audiobooks (../audiobooks in kindle-oasis-custom), started from Titos' Applications menu:
# Titos quits, `titos.sh` runs this, then starts Titos again. Copied to
# /var/local/titos/apps/audiobooks.sh by `mise run audiobooks:deploy`.
# It is installed on its own in /var/local/audiobooks.

AUDIOBOOKS_SH=/var/local/audiobooks/audiobooks.sh

if [ ! -f "$AUDIOBOOKS_SH" ] ; then
	eips -c > /dev/null 2>&1
	eips 2 2 "Audiobooks is not installed in /var/local/audiobooks." > /dev/null 2>&1
	sleep 3
	exit 1
fi

unset LD_LIBRARY_PATH
# Extra arguments (`--open <path>`) go through.
exec sh "$AUDIOBOOKS_SH" --from-titos "$@"
