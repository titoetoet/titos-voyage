#!/bin/sh
# >>> titos-voyage store (Titos lives in /mnt/us/titos-voyage/titos.ext3: mount it first)
# In the background: booted with the cable in, the userstore is the computer's until it's ejected
# (store.sh waits up to 30 minutes), and KMC's job shouldn't wait for that.
if [ -f /mnt/base-us/titos-voyage/store.sh ] || [ "$(lipc-get-prop com.lab126.volumd driveModeState 2> /dev/null)" != 0 ]; then
	cp /mnt/base-us/titos-voyage/store.sh /var/local/titos-store.sh 2> /dev/null
	setsid sh -c '
		sh /var/local/titos-store.sh mount 1800 || exit 1
		# Only with "Open at startup" on: its block, below, is in this file (scripts/autostart.sh).
		grep -q "^# >>> titos autostart" /mnt/us/emergency.sh && [ -f /mnt/us/custom/titos-autostart.sh ] && sh /mnt/us/custom/titos-autostart.sh
	' > /dev/null 2>&1 < /dev/null &
fi
# <<< titos-voyage store
# >>> titos autostart (Settings > This Kindle > Open at startup)
# Run by the block above once the store is mounted (titos.sh lives in it). Here too for
# scripts/autostart.sh, which looks for this marker; titos-autostart.sh runs once per boot, and
# tells titos.sh so (TITOS_AUTOSTARTED).
[ -f /var/local/titos/titos.sh ] && [ -f /mnt/us/custom/titos-autostart.sh ] && sh /mnt/us/custom/titos-autostart.sh
# <<< titos autostart
