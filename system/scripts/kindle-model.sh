# kindle-model.sh – which of Titos' Kindles this is, for the shell scripts (sourced: titos.sh,
# autostart.sh). The same rules and codes as crates/graphics/src/device.rs (`model_from_serial`),
# checked by tools/test-installer.sh; system/install/installer.sh has its own copy (it runs before
# Titos is installed).
# shellcheck shell=sh
#
#   kindle_model [usid file]   prints koa2, koa3, pw12 or kv; nothing (exit status 1) for any
#                              other Kindle, or when the serial can't be read
#
# Two kinds of serial numbers: starting with B or 9 (up to 2015), the device code is characters 3
# and 4 (`B013…`, the Voyage); the others, characters 4 to 6 (`G0011L…`). The kind is told apart
# first: characters 4 to 6 of a Voyage's serial can be a Paperwhite 12's code (`B0133H5…`), and
# taken for one it would get the Paperwhite's upstart job written on its root file system.
kindle_model() {
	_usid=$(head -c 16 "${1:-/proc/usid}" 2> /dev/null)
	case $_usid in
		B* | 9*)
			case $(printf %s "$_usid" | cut -c 3-4 | tr a-f A-F) in
				13 | 54 | 2A | 4F | 52 | 53) echo kv ;;
				*) return 1 ;;
			esac ;;
		?????*)
			case $(printf %s "$_usid" | cut -c 4-6) in
				0LM | 0LN | 0LP | 0LQ | 0P1 | 0P2 | 0P6 | 0P7 | 0P8 | 0S1 | 0S2 | 0S3 | 0S4 | 0S7 | 0SA) echo koa2 ;;
				11L | 0WQ | 0WP | 0WN | 0WM | 0WL) echo koa3 ;;
				33W | 33X | 346 | 349 | 3H3 | 3H5 | 3H8 | 3HA | 3J5 | 3JS) echo pw12 ;;
				*) return 1 ;;
			esac ;;
		*) return 1 ;;
	esac
}
