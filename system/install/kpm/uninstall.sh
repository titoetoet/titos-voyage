#!/bin/sh
# ;kpm uninstall titos: the Library entry goes, and Titos no longer opens at startup. Titos itself
# (/var/local/titos), the books, notes and settings stay: open it again with ;kpm install titos.
US=${TITOS_USERSTORE:-/mnt/us}
rm -f "$US/documents/Titos.sh"
sh "$(dirname "$0")/Titos.sh" remove
exit 0
