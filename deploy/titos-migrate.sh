#! /bin/sh
# Once per Kindle, before the first deploy of Titos: the install of Tito (the name until
# 2026-12-12) becomes Titos' (mise run titos:migrate). Runs on the Kindle (sh -s over SSH):
#   - Tito stopped as a deploy stops it (/tmp/tito_deploy: its tito.sh doesn't start the Amazon UI);
#   - /var/local/tito moved to /var/local/titos, with everything in it (tito.toml becomes
#     titos.toml; reading stats, feeds, logs, the AI and adblock settings stay as they are);
#   - Tito's own files of the old name removed (the deploy brings titos, titos.sh, titos-rescue);
#   - the kpm package "tito" and /mnt/us/Applications/Tito removed (kindle:install adds "titos").
# Then: mise run kindle:install, titos:deploy, apps:deploy, settings:deploy (mise run
# titos:migrate does it all), and Titos starts.
# Safe to run again: nothing to do once /var/local/tito is gone.
set -e
OLD=/var/local/tito
NEW=/var/local/titos

if ! [ -d "$OLD" ]; then
	echo "No $OLD: nothing to move."
	exit 0
fi
[ -e "$NEW" ] && { echo "$NEW is there already: move by hand." >&2; exit 1; }

exec 9> /tmp/kindle-deploy.lock
flock -n 9 || { echo "A deploy is running on the Kindle: try again later." >&2; exit 1; }

if pidof tito > /dev/null; then
	touch /tmp/tito_deploy
	# shellcheck disable=SC2046
	kill $(pidof tito)
	i=0
	while pidof tito > /dev/null; do
		i=$((i + 1))
		# shellcheck disable=SC2046
		[ "$i" -eq 20 ] && kill -9 $(pidof tito) 2> /dev/null
		[ "$i" -ge 25 ] && { echo "Tito doesn't stop: not moved." >&2; exit 1; }
		sleep 1
	done
	echo "Stopped Tito."
fi
# Its loop, out of the way before its folder moves (it leaves after a deploy's stop anyway).
i=0
while pgrep -f '[t]ito/tito.sh' > /dev/null && [ "$i" -lt 10 ]; do
	sleep 1
	i=$((i + 1))
done
sh "$OLD/scripts/usb-ssh.sh" unwatch 2> /dev/null || true
rm -f /tmp/tito_deploy

mv "$OLD" "$NEW"
cd "$NEW"
[ -f tito.toml ] && mv tito.toml titos.toml
rm -f tito.toml.*.tmp tito tito-rescue tito.sh tito-sample.toml
echo "Moved $OLD to $NEW."

if [ -f /mnt/us/custom/kpm-app.sh ]; then
	sh /mnt/us/custom/kpm-app.sh remove tito || true
fi
rm -rf /mnt/us/Applications/Tito
rm -f /mnt/us/documents/Tito.sh
echo "Removed the kpm package tito and /mnt/us/Applications/Tito."
