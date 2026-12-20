#!/bin/sh
# Mở Titos từ KUAL (Oasis 2: không có KPM/scriptlet). Tách khỏi KUAL rồi thoát ngay, như
# system/applications/titos.sh.
if [ "$1" != "--detached" ]; then
	setsid sh "$0" --detached > /dev/null 2>&1 < /dev/null &
	exit 0
fi
sleep 2
if [ -e /var/local/titos/titos.sh ]; then
	exec sh /var/local/titos/titos.sh
else
	eips -c > /dev/null 2>&1
	eips 2 2 "Titos is not installed in /var/local/titos." > /dev/null 2>&1
fi
