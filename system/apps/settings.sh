#! /bin/sh
# Settings (../settings in kindle-oasis-custom), started by Tools → Settings:
# Titos quits, `titos.sh` runs this, then starts Titos again.
# Settings is installed on its own in /var/local/settings (`mise run settings:deploy`).

SETTINGS_SH=/var/local/settings/settings.sh

if [ ! -f "$SETTINGS_SH" ] ; then
	eips -c > /dev/null 2>&1
	eips 2 2 "Settings is not installed in /var/local/settings." > /dev/null 2>&1
	sleep 3
	exit 1
fi

unset LD_LIBRARY_PATH
exec sh "$SETTINGS_SH" --from-titos
