# Cloudy: requirements and plan (approved 2026-12-26)

Self-hosted file storage and collaboration. A light, fast replacement for Nextcloud, without PHP.

## Goals
- Open source (AGPL), private until usable, then public. Built for small installs (1-5 users), easy to run for strangers.
- First weekly use: upload and download files.
- Fast web browsing. Sync gets faster only when desktop sync arrives (later). Document opening may not improve, since OnlyOffice is the editor in use today.
- Files stay ordinary files on disk (`cat` works). No proprietary storage format.

## Scope
| Area | Release |
|---|---|
| Files, photo gallery, documents, spreadsheets, slides, notes, PDF tools, webhooks | v1 |
| Desktop sync, calendar, forms, public API, more UI languages, attaching Cloudy files to Kanb cards | later |
| Contacts, chat, video calls, email, AI features (OCR excepted) | never |

## Files
- Very large files (50 GB+): resumable, chunked uploads; downloads with range requests.
- Versions with restore; keep the last N per file (default 10, configurable), with an optional total size cap. Trash; retention configurable.
- Quotas, tags, favourites, shared folders.
- Previews: images, video, audio, PDF, text/code, RAW, HEIC, Office.
- Search: names, document text, OCR of scans and photos. OCR languages configurable.
- Thai file names and content must be searchable (substring/trigram matching, since standard full-text search does not split Thai words). UI is English first.
- Video plays in the viewer's browser. Server conversion is optional and off by default. A format the browser cannot play is offered as a download.

## Office and PDF
- OnlyOffice as an optional component: `.docx`/`.xlsx`/`.pptx` fidelity, live cursors, comments, mentions, track changes.
- PDF: view, annotate, fill forms, sign (drawn signature), merge, split.

## Sharing and accounts
- Share with users and groups; public links with password and expiry; upload-only links; view without download.
- Roles: view, comment, edit, manage, plus custom roles.
- Sign-in: password, TOTP 2FA, passkeys, SSO/OIDC; each switchable by the admin. App passwords for WebDAV.
- Accounts: admin-created, invite, or open sign-up; each switchable.
- Encryption: optional private folder, encrypted in the browser. No server preview, search, co-editing or `cat` for its contents.
- Activity feed per file; in-app and email notifications. Push and Discord later.

## Clients
- Web and installable phone app (PWA). Used from Linux, macOS, Windows, iPhone, iPad.
- WebDAV until desktop sync exists. Windows' built-in WebDAV client has a low default file size limit, raisable to about 4 GB (to verify), so large files go through the web there.
- No automatic phone photo upload.

## Look
Same style as Kanb. Light and dark; phone layout.

## Design
- Rust (Axum) + React + PostgreSQL. Reuse from Kanb: sign-in, 2FA, SSO, sign-up, setup code, mail, rate limits, audit log, secret encryption, CI and image build.
- One app container, plus a locked-down worker for thumbnails, OCR, PDF and media parsing, one job at a time.
- Uploaded HTML/SVG is never served as a page on the app's origin.
- Upload temp files, trash and versions live on the same filesystem as the files. Versions use reflinks where supported (btrfs, XFS); elsewhere each version is a full copy and counts toward quota.
- Files added or changed directly on the server are picked up by a file watcher plus periodic rescan. Cloudy keeps a reflink of the last state it saw, so that state can be restored; on filesystems without reflinks, outside edits cannot be undone.
- A file changed outside an open OnlyOffice session is not overwritten: the editor's result is saved as a conflict copy.
- The container runs as a configurable user and group, so the host user can read and edit the files.
- Files, upload temp files, trash and versions sit under a single bind mount, so renames stay atomic.
- Memory targets: app 512 MB, database 512 MB, worker 1 GB and one CPU core. OnlyOffice is extra.

## Import
From Nextcloud first (files, shares where possible), then Google Drive. Source data is never modified.

## Phases
v1 means all four phases. Nextcloud can be switched off after phase 2, once the import is verified.

1. **Daily file use:** accounts and 2FA, files, large uploads, versions, trash, sharing, shared folders, quotas, tags, favourites, installable web app (PWA), WebDAV, Nextcloud import.
   Done when: a 50 GB upload survives a dropped connection; `cat` on the server shows an uploaded file; a shell edit appears in the UI and the previous version restores; Linux, macOS, Windows, iPhone and iPad can reach files; a folder of 5,000 files lists in under 1 second.
2. **Office:** First time a cold and a warm document open on the current setup. Then OnlyOffice, activity feed, notifications.
   Done when: two people co-edit a `.docx` with live cursors and it reopens correctly in Microsoft Office; opening is no slower than the measured Nextcloud times.
3. **Find and view:** previews, gallery, video, search, OCR.
   Done when: a Thai phrase inside a scanned PDF is found, and indexing does not slow browsing noticeably.
4. **The rest:** notes, PDF tools, custom roles, passkeys and SSO, webhooks, Google Drive import, private folder.
   Done when:
   - SSO: someone signs in through an OpenID Connect provider; no admin can switch off the last way to sign in.
   - Passkeys: someone signs in with a passkey and no password; a passkey that did not verify the person is refused.
   - Custom roles: a role made by an admin can be shared with, and editing it changes what its holders can do.
   - Webhooks: a change reaches the address signed, and never names a file the hook's owner can't see.
   - Notes: written in the browser, saved as `.md` files; two people editing never silently lose text.
   - PDF tools: annotate, fill, sign, merge and split, with Thai text readable in the saved file.
   - Google Drive import: files and Google documents arrive; the Drive is only read.
   - Private folder: the server only ever holds ciphertext; a damaged or cut-off file is detected.

## Confirmed assumptions
- OnlyOffice instead of our own editors.
- The notification plan above.
- "Sign" means a drawn signature, not a certificate signature.
- Passkeys, SSO, custom roles, webhooks and the private folder can wait until phase 4.
- Keep the last 10 versions by default.
- Tasks: never (Kanb covers them).
- Kanb: later, attach Cloudy files to cards.

## Open
- What would make Cloudy clearly better than Nextcloud?
- Anything Cloudy must not do?

## Baseline: document opening on Nextcloud (2026-12-27)
Target for phase 2 ("no slower than"). 10-page `.docx`, Nextcloud 35 + ONLYOFFICE, through the public address, headless
browser on the main PC, five runs each, from requesting the editor page to a loaded editor.

| | median | range |
|---|---|---|
| Cold (empty browser cache, never-opened document) | 5.8 s | 5.3–6.3 s |
| Warm (reopened 15 s later) | 2.6 s | 2.3–3.6 s |

Compare with Cloudy only once it runs on the mini PC behind the same proxy.

### Nextcloud and Cloudy side by side on the mini PC (2026-12-27)
Both on the mini PC, reached over Tailscale on the home network through one local HTTPS proxy that copies the VPS layout.
Cloudy was a temporary copy with its own ONLYOFFICE (same 10.0 image), files on the same disk as Nextcloud. Same new
10-page `.docx` files, editor page to loaded editor, five runs each, alternating, after one discarded open.

| | Nextcloud median (range) | Cloudy median (range) |
|---|---|---|
| Cold | 3.3 s (3.1–5.0) | 2.0 s (2.0–2.2) |
| Warm | 1.7 s (1.6–1.9) | 1.3 s (1.2–1.3) |

Phase 2's "no slower than" holds on this path. Not measured for Cloudy: the public route through the VPS.
