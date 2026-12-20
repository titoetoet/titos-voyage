#! /bin/sh
# Calendar (../calendar in kindle-oasis-custom), started from the Applications menu:
# Titos quits, `titos.sh` runs this, then starts Titos again.
# It is installed on its own in /var/local/calendar (`mise run calendar:deploy`).

CALENDAR_SH=/var/local/calendar/calendar.sh

if [ ! -f "$CALENDAR_SH" ] ; then
	eips -c > /dev/null 2>&1
	eips 2 2 "Calendar is not installed in /var/local/calendar." > /dev/null 2>&1
	sleep 3
	exit 1
fi

unset LD_LIBRARY_PATH
exec sh "$CALENDAR_SH" --from-titos
