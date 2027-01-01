# Files of older versions

`old_files.py` answers one question before a release: does what the last releases saved still load?

It builds each released version from its tag and lets **it** write a battery save, a disk save, a save
state, a movie and the Datach's shared record. Then it builds this checkout and loads all of them,
through the code the hosts themselves use:

- **Desktop:** `BatterySave` and the save-state slots of `rustynes-frontend`, and its start of a saved disk.
- **Phones:** the bridge that both apps call (`rustynes-mobile`), not the apps.
- **libretro:** the built core through its C interface (`libretro_host.py`), not RetroArch.

The browser keeps the same bytes in its own stores; its native tests cover those.

```bash
python3 scripts/compat/old_files/old_files.py --work /a/folder/with/10GB v3.8.2 v3.8.3
```

Each version is a build of the whole desktop, so a run takes from twenty minutes to an hour for each, and
then some minutes for the files. `--read-only` reads the files of an earlier run again with the checkout as
it is now. `--every-mapper` adds an image for each mapper number. Linux only.

## Reading the table

One line for each kind of file and outcome, with the number of images and, where it is not plain, their names.

- `same`: every byte of the save is there. For a state, work RAM is compared too.
- `second half`, `its KiB at $7000`, `same, in each of 4 banks` and the like: the board's rule for an older
  file, in `docs/mappers.md`. Check that each is a rule and not news.
- `refused: ...`: with the text the player gets. Check that it was decided.
- `DIFFERENT` or `PANIC`: a fault, and the exit status is 1.

The images are made by `images.py`, with a program of our own. Nothing here is a game, and no game is needed.
A board that only a real dump reaches, by its checksum, is not covered.
