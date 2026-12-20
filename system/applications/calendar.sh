#!/bin/sh
# Name: Calendar
# Author: kindle-oasis-custom
# Launcher: tắt UI Amazon và mở lịch (calendar). Mở bằng cách gõ vào ô tìm kiếm của Amazon: ;kpm launch calendar
# Cài ở /mnt/us/Applications/Calendar/ và đăng ký gói kpm local (mise run calendar:deploy).
# Tách khỏi trình gọi (kpm hoặc scriptlet) và thoát ngay, như titos.sh.
if [ "$1" != "--detached" ]; then
    setsid sh "$0" --detached > /dev/null 2>&1 < /dev/null &
    exit 0
fi
sleep 2
exec sh /var/local/calendar/calendar.sh
