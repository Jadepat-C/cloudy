# Previews and search

A second container, the **worker**, makes thumbnails and reads the text in files. `deploy/compose.yaml` starts it
with Cloudy; without it (`WORKER_URL` empty) there are no thumbnails and search matches names only.

It opens files with ffmpeg, libvips, poppler, libraw and tesseract, so it is kept apart: it has no data folder, no
database and no secrets, its system is read-only, and its network only reaches the app, which hands it one file at a time.

## What is read
| Files | Thumbnail | Text searched |
|---|---|---|
| JPEG, PNG, GIF, WebP, TIFF, HEIC, AVIF | yes | by OCR |
| Camera RAW | the picture the camera put inside | no |
| Video | a frame | no |
| PDF | first page | yes; pages without text by OCR (the first 50 such pages) |
| Word, Excel, PowerPoint, OpenDocument | first page, with [OnlyOffice](OFFICE.md); files up to 50 MB | yes |
| Text, code, CSV (UTF-8 or Thai Windows) | no | yes |

Files over 300 MB are not opened (videos of any size get a thumbnail). Up to a million characters are kept per file.

## How long it takes
One file at a time, about a minute after it was last changed. Thumbnails come first, then documents, then OCR of
photos, which for a large library on a small machine can take days. Search finds names straight away.

## Settings (`deploy/.env`)
| Setting | Meaning |
|---|---|
| `OCR_LANGUAGES` | default `eng+tha`; other languages also need their `tesseract-ocr-data-…` package in the `Dockerfile` |
| `CLOUDY_CACHE` | folder for thumbnails (default `./cache`); a fast disk helps. Everything in it can be made again |
| `VIDEO_CONVERT` | `true` offers to re-encode videos a browser can't play. Slow, and uses a processor core |

The text read from files is kept in the database, so database backups contain it.

## OCR limits
OCR makes mistakes, Thai tone marks especially; search allows for the common ones in words like `น้ำ`. Handwriting
is rarely read.
