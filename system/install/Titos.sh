#!/bin/sh
# Name: Titos
# Author: Titos
# Icon: @ICON@
# UseHooks
# DontUseFBInk
#
# Titos' entry in the Kindle's Library, and its installer (docs/titos/INSTALL.md). The KPM package
# "titos" (;kpm install titos, system/install/kpm/) puts it in documents/, as does a copy over USB.
# The jailbreak's sh_integration then, since "# UseHooks" is in the header (the first six lines
# are all it reads):
#   on_install  as soon as the Library has indexed this file: install
#   on_run      "Titos" tapped in the Library: open Titos (not installed yet: install it)
#   on_remove   "Titos" deleted from the Library: don't open Titos at startup any more
# The work is in installer.sh (system/install/installer.sh, put below by deploy/installer-build.sh),
# written to /var/tmp and run detached: sh_integration waits for each hook, and the Library with it.
# A file named TITOS_UNINSTALL at the top of the Kindle's drive: tapping "Titos" removes Titos
# instead (installer.sh purge).
# An older sh_integration, without hooks, runs this file itself when it's tapped: same as on_run.

titos_installer() {
	cat << 'TITOS_INSTALLER_EOF'
@INSTALLER@
TITOS_INSTALLER_EOF
}

# Runs installer.sh with $1, detached unless $2 is "wait".
titos_installer_run() {
	f=/var/tmp/titos-installer.sh
	titos_installer > "$f.new" && mv -f "$f.new" "$f" || return 1
	if [ "$2" = wait ]; then
		sh "$f" "$1"
	else
		setsid sh "$f" "$1" > /dev/null 2>&1 < /dev/null &
	fi
}

on_install() {
	titos_installer_run install
}

on_run() {
	titos_installer_run run
}

on_remove() {
	titos_installer_run remove wait
}

# Run as a script, not sourced by sh_integration: by sh_integration without hooks (tapped), or by
# the KPM package's scripts (system/install/kpm/) with install, run or remove.
case ${0##*/} in
	*.sh)
		case $1 in
			install) titos_installer_run install ;;
			remove) titos_installer_run remove wait ;;
			purge) titos_installer_run purge wait ;;
			*) titos_installer_run run ;;
		esac ;;
esac
