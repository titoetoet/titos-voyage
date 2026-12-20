# Audiobooks

Audiobook player for the Kindle Oasis 3, on the ui crate (same kit as Notes, Flashcards…).
Screens: Library (continue listening, filters), Player, Chapters, Import (file browser from `/mnt/us`).

- Library, chapter and tag logic ported from [shellbooks](https://github.com/ducks/shellbooks)
  (MIT OR Apache-2.0): a `.m4b`/`.m4a` is one book with its chapters; the other audio files of a
  folder together are one book, a chapter per file (grouped by album tag; untagged files
  only when numbered, else a book each; `CD1`/`Disc 2` folders join the book above). Ticking
  a folder in Import imports every book under it.
- Decoding: symphonia (pure Rust): mp3, AAC (m4b/m4a), FLAC, Vorbis, WAV. HE-AAC isn't supported.
- Speed: linear resampling, so the pitch changes with the speed (as in shellbooks).
- Output: 16-bit stereo 44.1 kHz. The Kindle has no speaker and no ALSA card: sound only goes
  to Bluetooth headphones, through Amazon's mixer: `gst-launch-0.10 fdsrc ! … ! mixersink
  stream-type=Music sync=true` after `audiomgrd setFocus Music` (see `../docs/bluetooth.md`).
  Bluetooth is turned on and off in Titos' quick settings, not by Audiobooks; paired
  headphones reconnect by themselves within a few seconds of the radio coming on. Until
  `audiomgrd audioOutputConnected` is 1 the playback goes on silently (said once) and looks
  for the headphones again every 5 s. Pause and seek stop the pipeline; at the end of a
  file it stays open 3 s, so the tail is heard and the next file follows on. On the PC the
  PCM goes to `aplay`; `AUDIOBOOKS_SINK` = `null`, `mixer` or a command overrides it.
- Pairing (once, no Amazon UI needed, the headphones in pairing mode):
  `lipc-set-prop -i com.lab126.btfd DiscoverA2DP 1`, read the MAC in
  `lipc-hash-prop com.lab126.btfd ListDiscovered`, then `lipc-set-prop -s com.lab126.btfd Bond <MAC>`
  and `… Connect <MAC>` (with `btfd` running and `BTenable 1:1`).
- While playing, powerd's screen saver timer is reset every minute (suspend stops the sound).
  The power button pauses and saves.
- Background playback (started from Titos): Home on the Library while playing, or "Play in
  background" in the menu, gives the screen back to Titos and keeps playing, to read the
  feeds while listening. Every status bar (`widgets::draw_status_bar` in the ui crate) then shows
  the headphones and the file playing in its middle (`/tmp/now_playing`); in Titos a tap
  there opens Audiobooks again. In the background it quits, saved, when the playback stops
  (end of the book, sleep timer), the Kindle sleeps or `/mnt/us` goes to the PC; Titos stops
  it before a reboot, a power off or the Amazon UI. "Stop and exit" in the menu quits.

```sh
mise run audiobooks:testbooks   # test books (ffmpeg) for the emulator
mise run audiobooks:emulator    # AUDIOBOOKS_SINK=null: no sound
mise run audiobooks:test
mise run audiobooks:deploy && mise run audiobooks:run
```
