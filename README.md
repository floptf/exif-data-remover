# EXIF Data Remover

[![CI](https://github.com/floptf/exif-data-remover/actions/workflows/ci.yml/badge.svg)](https://github.com/floptf/exif-data-remover/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.95%2B-000000?logo=rust&logoColor=white)](https://www.rust-lang.org/)

A small, fast **Rust** desktop app for Windows that wipes hidden metadata from photos, videos and PDFs — 100% offline and without touching the pixels.

[Download the latest release](https://github.com/floptf/exif-data-remover/releases/latest) — grab the Windows installer (`EXIF-Data-Remover-Setup-*.exe`) or the standalone portable `.exe`. No runtime needed.

![EXIF Data Remover screenshot](docs/screenshot.png)

## Why

Every photo you take carries hidden data: camera and lens details, timestamps, GPS coordinates, author names, software history and even AI content credentials. Remove it before sharing a file, and you can share a clean copy — **the original is never modified**.

- Everything runs locally. There is no network code, no telemetry, no uploads, no accounts.
- Metadata is stripped at the container level. Image, audio and video payloads are copied byte-for-byte, so **there is no re-encoding** and no loss of quality.
- Cleaned files are written to a new path of your choice. Batch mode never overwrites files in the output folder — it adds a `-cleaned` suffix instead.

## Provenance and AI metadata

AI image tools write provenance records directly into the file: C2PA Content Credentials stored as JUMBF (OpenAI / ChatGPT images carry them in a PNG `caBX` chunk or a JPEG APP11 segment), XMP history and generator tags, IPTC and proprietary vendor chunks. EXIF Data Remover removes every one of them — PNG `caBX`, JPEG APP11, WebP `C2PA` / `JUMB`, HEIC / AVIF C2PA items and MP4 `uuid` boxes — so AI provenance checkers and metadata scanners such as [SynthID image detection](https://synthid.com/image-detection) find no AI metadata left in the cleaned copy.

This tool only removes metadata. It does not alter image pixels, so pixel-level watermarks embedded in the picture itself are outside its scope.

## Features

- **Single mode** — preview a file, press **Delete metadata**, and choose where to save the cleaned copy in a native Save As dialog.
- **Bulk mode** — drop in files or whole folders, pick one output folder, and clean everything in parallel. Each file shows its own status and result.
- **Drag and drop** — drop a file anywhere, or drop several files / a folder to start a batch.
- **Rust-native** — a single self-contained `.exe`, plus an optional Windows installer that registers the app in Settings > Apps with a clean uninstaller.
- A short **dust dissolve** plays over the preview once a file is cleaned.
- Clear per-file report: what was removed, size before/after and where the copy was saved.
- Resolution-aware UI scaling (including 1366×768 and other common laptop, desktop and HiDPI layouts).

## Supported formats

| Format | Extensions | What is removed |
| --- | --- | --- |
| JPEG | `.jpg` `.jpeg` `.jpe` `.jfif` | JFIF APP0, EXIF, GPS, XMP, IPTC / Photoshop APP13, C2PA / JUMBF APP11, comments, embedded thumbnails, other APP metadata |
| PNG | `.png` | `tEXt`, `zTXt`, `iTXt`, `eXIf`, `tIME`, XMP and C2PA (`caBX`) chunks, other ancillary metadata |
| WebP | `.webp` | `EXIF`, `XMP `, C2PA / JUMBF and other metadata chunks |
| GIF | `.gif` | Comments, plain-text extensions, XMP and other application extensions except looping |
| AVIF / HEIC / HEIF | `.avif` `.heic` `.heif` `.hif` | EXIF and XMP items, C2PA / JUMBF, UUID boxes, metadata containers |
| MP4 / MOV | `.mp4` `.m4v` `.mov` `.qt` | User data, metadata containers and tracks, C2PA / XMP UUID boxes, creation and modification timestamps |
| PDF | `.pdf` | Author, Creator, Producer, Title, Subject, Keywords, timestamps, XMP metadata streams and keys, metadata inside embedded JPEG images, PieceInfo, trailer ID |

Color profiles (ICC) are kept, so colors still render the same. Required technical data such as codec headers is kept too. If a JPEG, PNG or WebP relies on an orientation tag, a minimal orientation-only EXIF block is written so the cleaned photo still displays the right way up; all other EXIF fields are gone.

## How quality stays intact

The app does **not** decode and re-encode your media. It parses the file's container, removes the metadata segments, chunks or boxes, patches any offsets that moved, and writes the result. The compressed image, audio and video data is copied unchanged. Previews are decoded and scaled only for on-screen display.

## Build from source

Requirements:

- Windows 10 or 11
- Rust 1.95 or newer (stable toolchain)

```powershell
cargo build --release --bins
powershell -ExecutionPolicy Bypass -File scripts\pack-setup.ps1
```

The standalone app is written to `target\release\exif-data-remover.exe`. The pack script embeds that payload into `target\release\setup.exe` and writes a single self-contained installer to `dist\EXIF-Data-Remover-Setup-<version>.exe`. The installer copies the app into `%LOCALAPPDATA%\Programs\EXIF Data Remover`, creates Start menu and desktop shortcuts, and registers an uninstaller in Settings > Apps; no administrator rights are needed. For development:

```powershell
cargo run
cargo test --lib
```

The PowerShell-style UI font is loaded from Windows Fonts at runtime (`Cascadia Mono`, falling back to Cascadia Code, Consolas and Lucida Console). Nothing is bundled.

## Tests

`cargo test --lib` runs the unit test suite, which covers:

- JPEG, PNG, WebP, GIF, HEIF/AVIF, MP4/MOV and PDF stripping
- lossless round-trips (decoded pixels are identical before and after stripping)
- clean files staying byte-identical when there is nothing to remove
- resolution scaling and UI helpers

## Project layout

```text
build.rs             embeds the Windows icon into the executables
src/
  main.rs            native window bootstrap
  app.rs             UI, single and bulk workflows, drag and drop
  theme.rs           colors, fonts, DPI scaling
  preview.rs         on-screen thumbnail and preview decoding
  dust.rs            dissolve effect particles
  bin/
    setup.rs         installer / uninstaller UI
  strip/
    mod.rs           format detection and dispatch
    jpeg.rs          JPEG segment rewriter
    png.rs           PNG chunk rewriter
    webp.rs          RIFF / WebP chunk rewriter
    gif.rs           GIF block rewriter
    heif.rs          HEIF / AVIF meta box rewriter
    video.rs         MP4 / MOV box rewriter
    pdf.rs           PDF metadata cleaner
assets/              brand mark, logo, window icon and .ico
docs/                screenshot
scripts/             installer packaging script
```

## Privacy

- No network requests
- No analytics or telemetry
- No temporary files left behind
- Originals are never modified

## License

[MIT](LICENSE)
