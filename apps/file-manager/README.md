# File Manager on the Kindle

A file manager for the Kindle Oasis 3 in custom mode, on the ui crate (Titos' status bar,
drawing kit, keyboard style), in Titos' Applications menu ("Files"). Installed in
`/var/local/file-manager`, browses `/mnt/us` ("Kindle"), and starts again in the folder it was last
closed in.

## Using it

- **Header**: Home quits (back to Titos). Search filters the folder by name as you type.
  The grid/list button switches views (covers in the grid). ⋮: New folder, Hidden files, System folders,
  Sort by name/date/size, Open Trash, Empty Trash, Refresh screen (clears ghosting).
- **Breadcrumb**: tap a folder of the path to go there (long paths start with "…").
- **Tap a folder**: it opens. **Tap a file**: a sheet with its cover (EPUB, images) or
  icon, type, size, date, author (EPUB) or dimensions (images), and Open, Copy, Move,
  Rename, More (Select, Move to Trash, Delete for good).
- **Long press**: selection. Tap entries to add or remove them; the floating bar has
  Open, Copy, Cut, Rename, Trash and More (Select all, Details, Delete for good). ✓✓ in
  the header selects everything.
- **Copy/Cut, then Paste**: the bar at the bottom stays while you go to another folder;
  Paste copies or moves there in the background (name taken: "name (2).ext").
- **Pages**: page-turn buttons, swipe up/down, or the arrows at the bottom right. Swipe
  right: parent folder.
- **Open**: text files in pages (prose in Noto Sans, code and config in Source Code),
  images fitted to the screen. Other files open in their app (File Manager quits, Titos'
  `titos.sh` starts the app through the hand-off, `crates/ui/src/handoff.rs`): `.epub`/`.html`
  in Titos' Reader, `.md` in Notes, `.mp3`/`.m4b` in Audiobooks, `.tsv` imported into
  Flashcards (asks first). Without Titos installed, Markdown and TSV still show as text.
- **Trash**: `/mnt/us/documents/.trash` (hidden), shared with Titos.
- **System folders** (⋮, off by default): browse from `/` instead of `/mnt/us`. Nothing outside
  `/mnt/us` can be moved, renamed or deleted, nor `jobman`, `custom`, `Applications`,
  `emergency.sh`, `DISABLE_LAUNCHER` and the Voyage's `titos-voyage` in it: they can be opened and copied.

## Code

- `src/app.rs`: the screen (layout, hit-testing, drawing, actions). E-ink: a press
  refreshes only the button, page turns only the list, and every 6 turns a full refresh.
- `src/fs.rs`: listing, natural sort, sizes ("35.4 MB"), copy/move/trash/rename.
- `src/thumbs.rs`: EPUB covers and metadata, image thumbnails, read in one background thread.
- `src/viewer.rs`: the text and image viewer. `src/kbd.rs`: the on-screen keyboard (from Settings).
- Icons: Titos' set (`assets/icons`, see its README).

## Tasks

    mise run file-manager:test       # file operations, sizes, sort
    mise run file-manager:emulator   # on the PC (SDL2), browsing emulator-data/home
    mise run file-manager:deploy     # build, copy to the Kindle, apps/files.sh in Titos' menu
    mise run file-manager:run        # open it over SSH
    mise run file-manager:log

Emulator script, e.g. `FILE_MANAGER_SCRIPT="wait 1; tap 400 810; shot a.png; quit"`;
`FILE_MANAGER_START` opens a given folder. The sample home comes from `tools/sample-home.py`.

Not done: opening a book in Titos from here (Titos has no way to be told which book), restoring
from the Trash to the original folder (use Move), PDF covers (the document engine has no PDF).
