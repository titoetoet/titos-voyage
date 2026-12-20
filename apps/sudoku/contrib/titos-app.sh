#! /bin/sh
# Sudoku (../sudoku in kindle-oasis-custom), started from Titos' Applications menu:
# Titos quits, `titos.sh` runs this, then starts Titos again. Copied to
# /var/local/titos/apps/sudoku.sh by `mise run sudoku:deploy`.
# It is installed on its own in /var/local/sudoku.

SUDOKU_SH=/var/local/sudoku/sudoku.sh

if [ ! -f "$SUDOKU_SH" ] ; then
	eips -c > /dev/null 2>&1
	eips 2 2 "Sudoku is not installed in /var/local/sudoku." > /dev/null 2>&1
	sleep 3
	exit 1
fi

unset LD_LIBRARY_PATH
exec sh "$SUDOKU_SH" --from-titos
