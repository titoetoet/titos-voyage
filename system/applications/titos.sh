#!/bin/sh
# Name: Titos
# Author: kindle-oasis-custom
# Launcher: tắt UI Amazon và mở Titos. Mở bằng cách gõ vào ô tìm kiếm của Amazon: ;kpm launch titos
# Cài ở /mnt/us/Applications/Titos/ và đăng ký gói kpm local (mise run kindle:install).
# Phải tách khỏi trình gọi (kpm hoặc scriptlet) và thoát ngay, nếu không appmgrd kẹt
# và báo "application error" (PrimitiveOS v0.1.7; Jobman làm cùng cách).
if [ "$1" != "--detached" ]; then
    setsid sh "$0" --detached > /dev/null 2>&1 < /dev/null &
    exit 0
fi
sleep 2
exec sh /var/local/titos/titos.sh
