#! /bin/sh
# Wi-Fi Transfer (../wifi-transfer in kindle-oasis-custom), started from Titos'
# Applications menu ("Transfer"): Titos quits, `titos.sh` runs this, then starts Titos again.
# Copied to /var/local/titos/apps/transfer.sh by `mise run wifi-transfer:deploy`.
# It is installed on its own in /var/local/wifi-transfer.

WT_SH=/var/local/wifi-transfer/wifi-transfer.sh

if [ ! -f "$WT_SH" ] ; then
	eips -c > /dev/null 2>&1
	eips 2 2 "Wi-Fi Transfer is not installed in /var/local/wifi-transfer." > /dev/null 2>&1
	sleep 3
	exit 1
fi

unset LD_LIBRARY_PATH
exec sh "$WT_SH" --from-titos
