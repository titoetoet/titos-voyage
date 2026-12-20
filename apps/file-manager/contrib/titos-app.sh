#! /bin/sh
# The file manager (../file-manager in kindle-oasis-custom), started from Titos'
# Applications menu ("Files"): Titos quits, `titos.sh` runs this, then starts Titos again.
# Copied to /var/local/titos/apps/files.sh by `mise run file-manager:deploy`.
# It is installed on its own in /var/local/file-manager.

FM_SH=/var/local/file-manager/file-manager.sh

if [ ! -f "$FM_SH" ] ; then
	eips -c > /dev/null 2>&1
	eips 2 2 "The file manager is not installed in /var/local/file-manager." > /dev/null 2>&1
	sleep 3
	exit 1
fi

unset LD_LIBRARY_PATH
exec sh "$FM_SH" --from-titos "$@"
