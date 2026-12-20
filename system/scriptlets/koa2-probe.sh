#!/bin/sh
# Name: KOA2 Probe (Tito)
# Author: tito koa2 port
# Description: Read-only hardware probe for the Tito port. Writes /mnt/us/koa2-probe.txt.
#
# Scriptlet cho jb.sh/sh_integration: đặt ở /mnt/us/documents/, bấm như mở sách.
# Gọi probe.sh đã chép vào /mnt/us/tito-koa2/ (mise run koa2:install hoặc chép tay).
exec /bin/sh /mnt/us/tito-koa2/probe.sh
