# Home

The following swipe sequences are recognized:

- Arrow west/east: go to the first/last page.
- Arrow north: set the current directory to the library's path.
- Arrow south: toggle the search bar.

## Address bar

When the navigation bar is present, this optional bar can be shown by swiping from the top bar to the shelf, and hidden by swiping from the shelf to the top bar.

## Navigation bar

This optional bar can be shown by swiping from the top bar to the shelf, and hidden by swiping from the shelf to the top bar.

This bar shows at most `max-levels` directory levels starting at the current directory. It can be used to navigate within the directory hierarchy.

- Tap to select/de-select a directory.
- Swipe north/south to resize.
- Swipe west/east to go to the next/previous page.

## Shelf

This is a view of the books within the current directory.

- Swipe west/east to go to the next/previous page.
- Tap on a book entry to open it.

The following swipe sequences are recognized:

- Arrow west/east: go to the first/last page.
- Top or bottom left/right corner: go to the previous/next status change.

## Search bar

The input's text is interpreted as a regular expression, and a book will match if any of its title, subtitle, author, series or file path matches.

One can target specific fields or states using selectors. A selector is a sequence of characters that starts with a single quote and is followed by a letter which represent a field or a state.

### Field selectors

The text that will be searched for is given after the selector.

- *t*: title.
- *u*: subtitle.
- *a*: author.
- *y*: year.
- *l*: language.
- *p*: publisher.
- *s*: series.
- *e*: edition.
- *v*: volume.
- *n*: number.

### State selectors

An exclamation mark can be prepended to a state selector's letter to invert its meaning.

- *R*: reading.
- *N*: new.
- *F*: finished.
- *A*: has annotations.
- *B*: has bookmarks.
- *O*: opened after the given date and time.
- *D*: added after the given date and time.

## Bottom bar

Tap and hold the next/previous page icon to go the last/first page.

Tap the library label to bring up the library menu.

# Reader

## Viewer

Taps on the page, as on a Kindle (Settings → Reading → *Taps on the page* → *Like a Kindle*, the default):

- the left quarter of the page: previous page (previous results page in search mode);
- anywhere else: next page (next results page in search mode), with one thumb wherever it rests;
- a band along the top or the bottom of the page (an eighth of its height): show the top and bottom bars;
- with the bars shown, a tap on the page hides them and turns no page.

With *Three columns*, the page is cut in three columns, 1/5, 3/5 and 1/5 of its width: the left one goes back, the right one forward, the middle one shows or hides the bars, and two quick taps on a word select its sentence (on a picture, show it on the whole screen).

A link is followed wherever it's tapped. A hold on a picture shows it on the whole screen.

Swipe west/east to go to the next/previous page, slanted too (a thumb's swipe from the corner of the Kindle). A curved swipe stays a swipe: the arrow and corner gestures below are drawn with a sharp bend.

Swipe north/south to scroll the page stream when the zoom mode is fit-to-width. If the scroll mode is set to *page*, the scrolling is limited to the current page.

Rotate to change the screen orientation (one finger is the center, the other describes the desired rotation with a circular motion around the center: the two fingers should land and take off simultaneously).

Spread (resp. pinch) horizontally to switch the zoom mode to fit-to-width (resp. fit-to-page).
Spread (resp. pinch) vertically to switch the scroll mode to *screen* (resp. *page*).
Spread (resp. pinch) diagonally to zoom in (resp. out) on the current page (the zoom mode is set to *custom*).

When the zoom mode is *custom*:
- Tapping a peripheral region moves the view port in the corresponding direction.
- Swiping moves the view port in the swipe's opposite direction.

The following swipe sequences are recognized:

![Swipe Sequences](../artworks/swipe_sequences.svg)

- Arrow west/east: go to the previous/next chapter in normal mode, the first/last results in search mode.
- Arrow north/south: start searching text backward/forward.
- Top left/right corner: go to the previous/next bookmark.
- Bottom left corner: guess the frontlight if there's more than two frontlight presets defined, toggle the frontlight otherwise.
- Bottom right corner: toggle the dithering mode.

Simultaneous swipe sequences:

- Cross (east arrow with the left hand, west arrow with the right hand): go back to the home screen.
- Diamond (west arrow with the left hand, east arrow with the right hand): toggle the top and bottom bars.
- Top left/right multi-corner: go to the previous/next annotation or highlight.

### Text Selection

Hold a word to select it. To select more, tap another word: everything between the two is selected; a tap on a word further out (before or after) stretches the selection to it. Or tap and hold the first or last word, wait for the selection feedback, move your finger to the other end and lift it; to move an end of a selection, tap and hold it and slide. While text is selected, the top and bottom bars are hidden and a floating bar at the bottom of the screen (at its top when the selection is down there) offers *Look Up* (a single word: see *Dictionary* below), *Explain*, *Highlight*, *Note*, *To Notes*, *Search* and *Go To* (in a book with page names). A tap anywhere else, the selection included, drops it. Tapping a highlight opens its menu (remove it, add or edit its note).

In the reader, the top and bottom bars are shown by a tap at the top or bottom of the page (with *Three columns*: in the middle column), and hidden by any tap on the page or by turning the page.

## Bottom bar

Tap and hold the next/previous page icon to go the next/previous chapter.

## Top bar

Tap the title label to bring up the book menu.

# Home & Reader

Tap the bottom left and top right corners to do a full screen refresh.

Tap the top left and bottom right corners to take a screenshot.

## Menus

You can select a menu entry *without closing the menu* by tapping and holding it.

## Top bar

The frontlight can be toggled by holding the frontlight icon.

## Bottom bar

Tap the page indicator to go a specific page.

## Keyboard

The keyboard has three layers: letters, digits (*?123*) and symbols (*#+=*). Tap *shift* once for one capital, twice to lock the capitals. Hold the delete key to keep deleting.

The globe key switches Vietnamese (Telex) on and off; the space bar says which is on. Addresses and file names never go through Telex.

The strip above the keys moves the cursor (*‹* and *›*), hides the keyboard (on the right) and, in between, suggests up to three words that complete the word being typed, in English and in Vietnamese, the keyboard's language first. The marks can be left out: `viet` suggests *viết*, *việt*. Tap a word to put it in place of the letters typed, followed by a space (as it is: Telex doesn't change it). Suggestions are in Titos' fields, Global Search and Notes.

# Applications

Applications can be launched from the *Applications* submenu of the main menu.

You can go back to the previous view by tapping the top-left *back arrow*.

## Dictionary

*Look Up*, in the selection bar of a single word, shows its entry in the offline dictionaries, without Wi-Fi: first small, right under the word (over it near the bottom of the page), its first lines only; *Tap for more* opens it whole. A word not found as written is looked up in lower case and without its English inflection (*running* → *run*). Under the entry:

- *+ Flashcard* adds the word to the `Reading` deck of *Flashcards* (`/mnt/us/flashcards/Reading.tsv`): on the front, the headword and the sentence it was in; on the back, its pronunciation (when the dictionary gives one) and the start of its definition. A word already in the deck isn't added again, whatever the sentence.
- *Ask AI* replaces the entry with the AI's explanation of the word in its context (*Explain*, which needs Wi-Fi and an API key in *Settings → Reading → Explain*). Its popup has *+ Flashcard* too.
For a selection of several words, *Explain* in the selection bar asks the AI. Without any dictionary, *Look Up* says how to add one.

Every word *Look Up* finds is kept in the book's words (`vocabulary.json`, next to Titos): it's underlined with gray dots wherever it comes again in the book, and listed, with the start of its meaning, in the *Words* tab of *Contents*. There, a tap on a word goes to where it was looked up, its bin takes it off the list, and *+ N to Flashcards* adds those not there yet to the `Reading` deck, as *+ Flashcard* would (a ✓ marks them).

Dictionaries are in the StarDict format: `<name>.ifo`, `<name>.idx` (or `.idx.gz`), `<name>.dict` or `<name>.dict.dz`, and optionally `<name>.syn`. Copy them, in a folder of their own or not, into `dictionaries` at the top of the Kindle's USB drive (`/mnt/us/dictionaries`, next to `documents`); every dictionary there (in subfolders too) is searched. Dictionaries added later are found once they're read, which starts with the next word looked up: while the indexes are being read (after opening a book, or after the USB drive was used), *Look Up* says to try again in a moment. A `.dict.gz` that wasn't made with `dictzip` is read only up to 8 MB once inflated; run `dictzip` on a bigger one's `.dict`, or unzip it. In the emulator, the folder is `dictionaries` in its run directory; `TITOS_DICTIONARIES` sets another one.

# Input Fields

Tapping an input field will:
- Focus the input field if it isn't.
- Move the cursor under your finger if it is.

Tap and hold inside an input field to bring up the input history menu.
