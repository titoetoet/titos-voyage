# The port closed again (launcher-prestart.sh), the traps that would close it dropped.
close_port
trap - EXIT HUP INT TERM
