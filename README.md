# Cloudy

Self-hosted file storage and collaboration. Your files stay ordinary files on disk.

Early development: not ready for real data. Plan: [docs/REQUIREMENTS.md](docs/REQUIREMENTS.md).

## Works now
- Accounts (by the admin, by invite or open sign-up), two-factor sign-in with recovery codes
- Sign in with a username or email address, reset a forgotten password by email
- [Passkeys and single sign-on](docs/SIGN-IN.md) (e.g. Google), each way of signing in switchable
- Upload of files and folders (resumable), download (folders as zip), rename, move, versions, trash
- Files added or edited directly on the server are picked up
- Sharing with people and groups, your own sharing roles, team folders, public links (view, download, upload or edit; password, expiry, a name), size limits. Moving someone else's file
  into your own folder leaves the original in their trash. Only the owner (or a team folder's managers) can delete from it for good
- A profile with display name, picture, colour and light or dark theme; an Admin area for users, groups and settings
- Email notifications, with the mail server set under Admin → Email (or `SMTP_URL` and `SMTP_FROM`)
- Favourites, coloured tags and a Recent page
- A folder tree, drag and drop, and a sidebar you can rearrange
- Locking files and folders against being deleted, moved or renamed, or as view only
- With Docker Compose, the file folder is closed to other accounts on the server. Files are not encrypted: for that,
  put them on an encrypted disk
- An activity log for administrators: sign-ins, and changes to accounts, sharing and settings
- A list of signed-in browsers and a sign-in history for each person, with sign-out and WebDAV password removal
- Storage and system pages for administrators, and an announcement banner. The system page asks GitHub for the latest release; `UPDATE_CHECK=false` turns that off
- WebDAV, installable web app
- Thumbnails and previews, a viewer for pictures, video, audio, PDF and text, and a Photos page
- [Search by name and by content](docs/SEARCH.md), including text in scans and photos (OCR), Thai included
- [Editing documents, spreadsheets and presentations together](docs/OFFICE.md) with OnlyOffice (optional)
- Activity history per file, notifications in the app and by email
- Notes: a live Markdown editor for the files in your Notes folder, with tables, checklists and pasted pictures
- A preview when you rest the pointer on a file or folder
- PDF editing in OnlyOffice (text, pages, comments, stamps, signatures, forms, redaction); without it, basic tools to fill forms, add text, highlight and sign. Join and extract pages either way. The free OnlyOffice can't edit on phones and tablets, so PDFs use the basic tools there
- An optional [private folder](docs/PRIVATE-FOLDER.md), encrypted in the browser
- [Webhooks](docs/WEBHOOKS.md)
- [Import from Nextcloud and Google Drive](docs/IMPORT.md)

## Install
Needs Docker, and a reverse proxy with HTTPS in front.

    cd deploy
    ./setup.sh
    docker compose up -d --build

To use the published images (x86-64) instead of building, add these to `deploy/.env`:

    CLOUDY_IMAGE=ghcr.io/jadepat-c/cloudy:0.1.0
    CLOUDY_WORKER_IMAGE=ghcr.io/jadepat-c/cloudy-worker:0.1.0

and run `docker compose pull && docker compose up -d --no-build`.

The app listens on `127.0.0.1:8090`. Open your address and enter the setup code to create the first account.

- **Reverse proxy:** allow large request bodies and don't buffer them (nginx: `client_max_body_size 0;`,
  `proxy_request_buffering off;`), and pass `X-Forwarded-For`.
- **SELinux:** label the data folder once: `chcon -Rt container_file_t <folder>`.
- **Very many folders:** each one is watched. If the log complains, raise `fs.inotify.max_user_watches` on the host.
- **Back up** the data folder, the database and `deploy/.env` (without `SECRET_KEY`, two-factor sign-in, single sign-on secrets and the Google client are lost).
- Lost two-factor device and codes: `docker compose run --rm app reset2fa --username <name>`.

## Connect as a drive (WebDAV)
Address `https://your.address/dav/`, your username, and an app password made under Profile → Devices.

- Windows' built-in client needs HTTPS and refuses large files (its default limit is about 50 MB, at most 4 GB).
  Use the browser or [rclone](https://rclone.org) for those.
- rclone: choose type `webdav`, vendor `owncloud`, so file dates are kept.

## Data folder
`files/<username>/` holds people's files, `files/Shared/<name>/` team folders. `.cloudy/` holds versions, trash and
uploads in progress. Keep both on one mount. Edits made on the server can be undone only on filesystems with reflinks
(btrfs, XFS).

## Development
Needs Docker, Rust and Node. `dev/run.sh` builds and runs on http://localhost:8090; the setup code is in the log.

    docker compose -f dev/compose.yaml up -d
    cargo test --manifest-path backend/Cargo.toml    # on btrfs or XFS
    cargo build --manifest-path backend/Cargo.toml && python3 tests/e2e.py

## Licence
AGPL-3.0-or-later
