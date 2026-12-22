#!/bin/sh
# ;kpm uninstall titos: the Library entry goes, and Titos no longer opens at startup. Titos itself
# (/var/local/titos), the books, notes and settings stay: open it again with ;kpm install titos.
# With a file (or folder) named TITOS_UNINSTALL at the top of the Kindle's drive, Titos itself is
# removed too (installer.sh purge: the notes and settings are saved on the drive first). Asked
# for that way, not done by every uninstall: kpm may run this script for other reasons.
# A purge that is refused (Titos running, no room for the data, the Paperwhite not on its
# charger…): kpm removes its package all the same, so what an uninstall always did is done, and
# what was kept is said.
US=${TITOS_USERSTORE:-/mnt/us}
DIR=$(dirname "$0")
PURGE=
if [ -e "$US/TITOS_UNINSTALL" ]; then
	sh "$DIR/Titos.sh" purge && exit 0
	PURGE=refused
fi
rm -f "$US/documents/Titos.sh"
sh "$DIR/Titos.sh" remove
if [ -n "$PURGE" ]; then
	echo "Titos could not be removed: the reason is in \"Titos - uninstall\" in the Library."
	echo "Titos itself, your notes and settings are still on the Kindle; it no longer opens at startup."
	echo "To try again: ;kpm install titos, a file named TITOS_UNINSTALL at the top of the Kindle's"
	echo "drive if it isn't there any more, then ;kpm uninstall titos."
else
	echo "Titos no longer opens at startup; Titos itself, your notes and settings are still on the Kindle."
	echo "To remove them too: make an empty file named TITOS_UNINSTALL at the top of the Kindle's drive,"
	echo "then ;kpm install titos and ;kpm uninstall titos again."
fi
exit 0
