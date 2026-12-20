# YM2608 (OPNA) and YMF288 (OPN3-L) documentation: where to get it

**Dated supplemental reference, 2026-12-15**, for v3.7.5's EPSM work
([`to-dos/archive/plans/v3.7.x/v3.7.5-plan.md`](../to-dos/archive/plans/v3.7.x/v3.7.5-plan.md)). The Yamaha
documents below are copyrighted and state no redistribution grant, so they are
**kept on disk only**, under `ref-docs/Datasheets/` (gitignored as
`/ref-docs/Datasheets/*.pdf`), the same way as the SDRAM datasheets
([`2026-11-15-sdram-datasheet-sources.md`](2026-11-15-sdram-datasheet-sources.md)).
This note records where they come from.

The four Yamaha links are the ones the nesdev wiki's
[EPSM audio](https://www.nesdev.org/wiki/EPSM_audio) page cites (oldid 24697),
except the English transcription, which comes from a separate search because
the wiki's link no longer serves the file.

| Document | Language | Public location (checked 2026-12-15) | Size |
| --- | --- | --- | --- |
| YM2608 (OPNA) Application Manual | Japanese (original) | <https://theretroweb.com/chip/documentation/ym2608-applicatin-manual-jp-67b9ef528ddcb605215687.pdf> | 7,836,557 bytes |
| YM2608 (OPNA) data sheet | Japanese (original) | <https://theretroweb.com/chip/documentation/ym2608-data-sheet-jp-67b9ef528c27f117349120.pdf> | 2,341,205 bytes |
| YM2608 (OPNA) Application Manual, transcribed by Nemesis | English | <https://csclub.uwaterloo.ca/~pbarfuss/YM2608J_Translated.PDF> | 411,926 bytes |
| YMF288 (OPN3-L) data sheet | Japanese (original) | <https://www.quarter-dev.info/archives/yamaha/YMF288.pdf> | 2,111,230 bytes |

The wiki's own English link,
`https://www.vgmpf.com/Wiki/images/d/de/YM2608_Manual_%28Translated%29.pdf`,
returned a 3-byte HTML body instead of a PDF on 2026-12-15.

Sizes are the servers' `Content-Length` on 2026-12-15. All four were downloaded
on 2026-12-15 (maintainer approval) at exactly those sizes, into
`ref-docs/Datasheets/` (confirmed ignored: `git check-ignore` matches the
`/ref-docs/Datasheets/*.pdf` pattern):

| Local file | Pages | SHA-256 |
| --- | --- | --- |
| `YM2608_Application_Manual_JP.pdf` | 68 | `b752d996082c04a79f6dcc055b0dbc86095166572ba1841cc2cb72036f28f661` |
| `YM2608_Data_Sheet_JP.pdf` | 21 | `ce5825921d85701bb7598a57a6e3946fe8e072ddc2542dfe336db8129fa8cb5a` |
| `YM2608_Application_Manual_EN_Nemesis.pdf` | 56 | `570b6210cb98bb5651ff6c1a303b9f65c5fff5b54627ad8d81760b844349ee81` |
| `YMF288_Data_Sheet_JP.pdf` | 24 | `bffc7e2c12c39333853a65f5db1b02f9dabdc3dc518ea3e0062efea822a4bfc5` |

All four carry a text layer (`pdftotext` from poppler extracts it). The English
transcription states on its title page that it is an OCR plus machine
translation from 2008, so **where it and a Japanese original disagree, the
Japanese original wins.**

## What is deliberately not here

- **The YM2608 rhythm ROM** (`ym2608_adpcm_rom.bin`, 8 KiB). It is chip
  content, not documentation, and is never committed or downloaded by the
  project. The user supplies it (plan decision D-1).
- **Emulator source code for these chips** (ymfm, MAME, Nuked-OPN2/OPNA,
  Genesis Plus GX, openMSX, Mesen2/MesenCE/Mesen-X). It is outside the
  documentation boundary in the plan.
