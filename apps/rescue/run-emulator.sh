#! /bin/sh
# Run Titos' rescue screen on the PC (SDL2), emulating a Kindle Oasis 3, in ./emulator-data
# (its info.log: RESCUE_LOG; RESCUE_CABLE=1: the USB cable is in). Prints the choice.
cd "$(dirname "$0")" || exit 1
cargo build --features emulator --bin titos-rescue-emulator || exit 1
mkdir -p emulator-data
cd emulator-data || exit 1
[ -e fonts ] || ln -s ../../../assets/fonts fonts
[ -e icons ] || ln -s ../../../assets/icons icons
[ -e info.log ] || printf -- '--- start (emulator)\nthread main panicked: example\n--- exit 101\n' > info.log
exec ../../../target/debug/titos-rescue-emulator "$@"
