# Until 2026-12-06 the notes lived in /mnt/us/notes: move them here once (only when NOTES_DIR
# isn't set), into a data/ that is still empty: copied whole aside first, so a copy cut off
# leaves data/ empty and is done again; the old folder goes only once the copy is in place.
# Notes already in data/ are never written over: an old folder that is back (restored from a
# backup, a copy cut off before) stays where it is, for whoever put it there.
if [ -z "$NOTES_DIR" ] && [ -d /mnt/us/notes ] && [ -z "$(ls -A data 2> /dev/null)" ] ; then
	rm -rf data.moving
	if mkdir data.moving && cp -a /mnt/us/notes/. data.moving/ ; then
		rm -rf data && mv data.moving data && sync && rm -rf /mnt/us/notes
	else
		rm -rf data.moving
	fi
fi
