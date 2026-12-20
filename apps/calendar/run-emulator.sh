#! /bin/sh
# Run Calendar on the PC (SDL2), emulating a Kindle Oasis 3. The events are kept in
# ./emulator-data/calendar.json (Notes' emulator adds its reminders there too), .ics files
# are imported from and exported to ./emulator-data/ics.
cd "$(dirname "$0")" || exit 1
[ -e fonts ] || ln -s ../../assets/fonts fonts
cargo build --features emulator --bin calendar-emulator || exit 1
mkdir -p emulator-data
cd emulator-data || exit 1
[ -e fonts ] || ln -s ../fonts fonts
export TITOS_CALENDAR="${TITOS_CALENDAR:-$PWD/calendar.json}"
exec ../../../target/debug/calendar-emulator "$@"
