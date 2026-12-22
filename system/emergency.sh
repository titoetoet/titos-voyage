#!/bin/sh
# Tự mở Titos khi boot (chỉ lần đầu mỗi lần boot). Cài ở /mnt/us/custom/titos-autostart.sh
# (scripts/kindle-setup.sh); /mnt/us/emergency.sh gọi nó từ một khối có đánh dấu khi "Open at
# startup" bật (scripts/autostart.sh). Bản cũ hơn chép nguyên file này vào /mnt/us/emergency.sh.
# KMC (/etc/upstart/kmc.conf, có sẵn từ jailbreak) chạy emergency.sh khi có framework_ready, nên
# không cần sửa rootfs. UI Amazon lên trước (~40 giây), rồi titos.sh tắt nó đi.
# Lối thoát: có /mnt/us/DISABLE_LAUNCHER thì không làm gì (titos.sh cũng kiểm tra).
[ -f /mnt/us/DISABLE_LAUNCHER ] && exit 0
[ -f /var/local/titos/titos.sh ] || exit 0
# KMC chạy file này ở MỌI framework_ready, kể cả khi UI Amazon được bật lại (menu
# "Amazon UI" của Titos): không chặn thì 20 giây sau Titos tắt UI Amazon đi (2026-12-05).
# Chỉ tự mở Titos một lần mỗi lần boot: /var là tmpfs, reboot là mất dấu.
BOOT_MARK=/var/tmp/titos-autostarted
[ -e "$BOOT_MARK" ] && exit 0
: > "$BOOT_MARK"
# Chờ kppmainapp lên hẳn rồi mới tắt framework. setsid: không dính vào job kmc.
# TITOS_AUTOSTARTED: titos.sh biết là máy tự mở, không phải người dùng bấm (sau một lần reboot để
# về UI Amazon, nó chỉ từ chối lần tự mở này).
setsid sh -c 'sleep 20; export TITOS_AUTOSTARTED=1; exec sh /var/local/titos/titos.sh' > /dev/null 2>&1 < /dev/null &
exit 0
