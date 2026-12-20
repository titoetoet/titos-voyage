#! /bin/sh
# Run Flashcards on the PC (SDL2), emulating a Kindle Oasis 3. Decks and the schedule go to
# ./flashcards-data.
cd "$(dirname "$0")" || exit 1
[ -e fonts ] || ln -s ../../assets/fonts fonts
exec cargo run --features emulator --bin flashcards-emulator "$@"
