#! /bin/sh
# Name of the Wi-Fi network. On the Kindle, wifid's `currentEssid` is a hash property
# (`lipc-get-prop` can't read it): ask wpa_supplicant instead.
wpa_cli -i wlan0 status 2> /dev/null | sed -n 's/^ssid=//p'
