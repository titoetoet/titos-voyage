#! /bin/sh
# Notes (../notes in kindle-oasis-custom), started from Titos' Applications menu:
# Titos quits, `titos.sh` runs this (with the hand-off's arguments), then starts Titos again. Copied to
# /var/local/titos/apps/notes.sh by `mise run notes:deploy`.
# It is installed on its own in /var/local/notes.

NOTES_SH=/var/local/notes/notes.sh

if [ ! -f "$NOTES_SH" ] ; then
	eips -c > /dev/null 2>&1
	eips 2 2 "Notes is not installed in /var/local/notes." > /dev/null 2>&1
	sleep 3
	exit 1
fi

unset LD_LIBRARY_PATH
exec sh "$NOTES_SH" --from-titos "$@"
