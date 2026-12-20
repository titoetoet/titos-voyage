#! /bin/sh
# The calculator (../calculator in kindle-oasis-custom), started from the Applications menu:
# Titos quits, `titos.sh` runs this, then starts Titos again.
# It is installed on its own in /var/local/calculator (`mise run calculator:deploy`).

CALCULATOR_SH=/var/local/calculator/calculator.sh

if [ ! -f "$CALCULATOR_SH" ] ; then
	eips -c > /dev/null 2>&1
	eips 2 2 "The calculator is not installed in /var/local/calculator." > /dev/null 2>&1
	sleep 3
	exit 1
fi

unset LD_LIBRARY_PATH
exec sh "$CALCULATOR_SH" --from-titos
