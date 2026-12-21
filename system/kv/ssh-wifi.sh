#!/bin/sh
# Name: SSH Wi-Fi
# Author: titos-voyage
# UseHooks
# DontUseFBInk
#
# Bật SSH (dropbear, chỉ nhận key) trên Wi-Fi cổng 22, hiện địa chỉ IP lên màn hình.
# Chạy /mnt/us/tito-koa2/ssh-wifi.sh (system/scripts/koa2-ssh-wifi.sh của Titos).
# on_install: ngay khi Library index file này; on_run: khi bấm vào.

ssh_wifi() {
	setsid /bin/sh /mnt/us/tito-koa2/ssh-wifi.sh > /dev/null 2>&1 < /dev/null &
}

on_install() { ssh_wifi; }
on_run() { ssh_wifi; }
on_remove() { :; }

case ${0##*/} in
	*.sh) ssh_wifi ;;
esac
