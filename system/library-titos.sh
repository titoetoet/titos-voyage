#!/bin/sh
# Name: Titos
# Author: Titos
# Icon: @ICON@
# DontUseFBInk
#
# "Titos" in the Kindle's Library, to go back to Titos from the Amazon UI: tapping it runs this
# file (sh_integration of the jailbreak). Put in documents/ by scripts/kindle-setup.sh when there's
# no Titos entry there yet (one from the install page, system/install/Titos.sh, does the same and
# more). No "# UseHooks": being indexed must not open Titos (the Amazon UI was chosen).
# Detached, and it returns at once: the Library waits for it.
if [ "$1" != "--detached" ]; then
	setsid sh "$0" --detached > /dev/null 2>&1 < /dev/null &
	exit 0
fi
[ -f /var/local/titos/titos.sh ] || exit 0
sleep 2
exec sh /var/local/titos/titos.sh
