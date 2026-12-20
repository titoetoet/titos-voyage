#! /bin/sh
# Run Notes on the PC (SDL2), emulating a Kindle Oasis 3. Notes go to ./notes-data.
cd "$(dirname "$0")" || exit 1
[ -e fonts ] || ln -s ../../assets/fonts fonts
# Reminders go to the calendar of Calendar's emulator.
export TITOS_CALENDAR="${TITOS_CALENDAR:-$PWD/../calendar/emulator-data/calendar.json}"
exec cargo run --features emulator --bin notes-emulator "$@"
