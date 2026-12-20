## Modes

With both modes, the reading states are stored within the `.reading-states` directory.

### Database

The files and directories are read from a cached portion of the filesystem — the database — built and updated during the import phase, stored in `.metadata.json`.

The shelf displays the descendants of the current directory.

### Filesystem

The files and directories are read directly from the filesystem.

The shelf displays the direct children of the current directory.

## Library Backups

You can make a backup of a library with:

```sh
rsync -vurt --delete EREADER_LIBRARY_PATH/ COMPUTER_LIBRARY_PATH/
```
