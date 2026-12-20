#! /bin/sh
# Flashcards (../flashcards in kindle-oasis-custom: FSRS schedule, decks in /mnt/us/flashcards),
# started from the Applications menu: Titos quits, `titos.sh` runs this, then starts Titos again.
# It is installed on its own in /var/local/flashcards (`mise run flashcards:deploy`).

FLASHCARDS_SH=/var/local/flashcards/flashcards.sh

if [ ! -f "$FLASHCARDS_SH" ] ; then
	eips -c > /dev/null 2>&1
	eips 2 2 "Flashcards is not installed in /var/local/flashcards." > /dev/null 2>&1
	sleep 3
	exit 1
fi

unset LD_LIBRARY_PATH
exec sh "$FLASHCARDS_SH" --from-titos "$@"
