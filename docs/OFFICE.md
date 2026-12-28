# Document editing

Optional. It uses [OnlyOffice Document Server](https://www.onlyoffice.com/) for `.docx`, `.xlsx` and `.pptx`, with live
cursors, comments, mentions and track changes. Other office formats and PDF open read-only.

It also draws the thumbnails of office files. That means every new or changed document is opened by the document server
in the background, not only the ones people open.

## With the bundled server
Answer the question in `deploy/setup.sh`, or add to `deploy/.env`:

    COMPOSE_PROFILES=office
    ONLYOFFICE_URL=https://office.example.com
    ONLYOFFICE_JWT_SECRET=<64 random characters>

Point your reverse proxy at `127.0.0.1:8088` for that address. It needs WebSocket upgrades and the headers
`Host`, `X-Forwarded-Host` and `X-Forwarded-Proto`.

## With a server you already run
| Setting | Meaning |
|---|---|
| `ONLYOFFICE_URL` | where browsers reach it (may include a path) |
| `ONLYOFFICE_INTERNAL_URL` | where Cloudy reaches it |
| `ONLYOFFICE_CLOUDY_URL` | where it reaches Cloudy |
| `ONLYOFFICE_JWT_SECRET`, `ONLYOFFICE_JWT_HEADER` | the same as the server's |

The server must be allowed to fetch from Cloudy's address (`ALLOW_PRIVATE_IP_ADDRESS=true` on a private network).
For it to keep retrying a save while Cloudy is down, add the settings in `deploy/onlyoffice.json` to its configuration;
by default it gives up after a few seconds.

## Saving
- The file on disk is updated when the last person closes the document, when someone presses Ctrl+S, and about once a
  minute while it is open.
- One earlier version is kept per editing session.
- A file changed elsewhere while it was being edited (shell, WebDAV, upload) is never overwritten: the editor's result
  is saved beside it as `name (conflict …)`.
- Before restarting or upgrading the document server (or the machine), close open documents. Saves it has not yet
  handed to Cloudy are only in its memory: if Cloudy is down and the document server restarts before Cloudy is back,
  everything typed since Cloudy went down is lost.
- The document server restarts its own services about 90 seconds after every start. Wait two minutes after starting or
  rebooting before editing.
