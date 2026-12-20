#!/bin/sh
# KPM package "titos" (docs/titos/INSTALL.md): ;kpm install titos. kpm runs this from the package's
# folder (/mnt/us/kmc/kpm/packages/titos), with "upgrade" for ;kpm upgrade.
# It puts Titos.sh in the Library ("Titos": tap it to open Titos) and starts its installer, which
# downloads the latest release and opens Titos when it's done. Already installed (an upgrade of
# this package): only the Library entry and what Titos keeps on /mnt/us are refreshed; newer
# Titos versions come through Titos' own Software update.
US=${TITOS_USERSTORE:-/mnt/us}
mkdir -p "$US/documents" || exit 1
cp Titos.sh "$US/documents/Titos.sh.new" && mv -f "$US/documents/Titos.sh.new" "$US/documents/Titos.sh" || exit 1
# Detached: kpm waits for this script. The Library's on_install (once kpm's scan indexes Titos.sh)
# may start it too: the installer's lock lets one run.
sh ./Titos.sh install
echo "Titos: installing in the background (a minute or two, keep Wi-Fi on). It opens when it's done."
echo "Afterwards: \"Titos\" in the Library, or ;kpm launch titos."
