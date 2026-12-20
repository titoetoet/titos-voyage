#! /bin/sh
ip -4 addr show wlan0 2> /dev/null | awk '/inet /{sub(/\/.*/, "", $2); print $2; exit}'
