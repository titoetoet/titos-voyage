#!/bin/sh
# Name: Calculator
# Author: kindle-oasis-custom
# Launcher: tắt UI Amazon và mở máy tính (calculator). Mở bằng cách gõ vào ô tìm kiếm của Amazon: ;kpm launch calculator
# Cài ở /mnt/us/Applications/Calculator/ và đăng ký gói kpm local (mise run calculator:deploy).
# Tách khỏi trình gọi (kpm hoặc scriptlet) và thoát ngay, như titos.sh.
if [ "$1" != "--detached" ]; then
    setsid sh "$0" --detached > /dev/null 2>&1 < /dev/null &
    exit 0
fi
sleep 2
exec sh /var/local/calculator/calculator.sh
