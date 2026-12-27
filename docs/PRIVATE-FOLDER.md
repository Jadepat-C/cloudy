# Private folder

An optional folder, `Private.encrypted`, one per person. Files are encrypted in the browser; the server only stores them.

**What it protects against:** someone who reads the disk, a backup or the database. Names and contents are unreadable
to them.

**What it does not protect against:**
- A server that has been taken over: it serves the web page, so it can serve one that sends your passphrase away.
- Deletion, or putting back an older copy of a file: neither can be detected.
- It does not hide how many files there are, their sizes or when they were uploaded.
- A weak passphrase: whoever has the files can try guesses offline.
- An old copy: changing the passphrase does not help against someone who has an earlier backup of `keys.json` and knows
  the old passphrase. The key that encrypts the files stays the same.

**Lose both the passphrase and the recovery key and the files are gone.** Nobody can recover them.

No previews, search, sharing, editing, WebDAV writing or `cat` for what is in it. A file may be up to 1 GB. A copy of a
file that was already elsewhere in Cloudy stays there, in the trash and in its versions, until you delete those.
Uploading needs HTTPS (or `localhost`): browsers only offer encryption there.

## Getting files back without Cloudy
```sh
node tools/decrypt-private.mjs <path to Private.encrypted> <output folder>
```
It asks for the passphrase or recovery key. Names changed after upload are kept only in the database, so files come
out under the names they were uploaded with.

## Format
All integers are big-endian. HKDF is HKDF-SHA256, the cipher AES-256-GCM with a 16-byte tag appended.

**`keys.json`** (also in the database, which is used only if this file is missing or broken): `{v:1, kdf:"PBKDF2-SHA256", iterations, salt, pass:{iv,ct}, recovery:{iv,ct}}`,
bytes as base64. A random 32-byte **folder key** is encrypted twice:
- `pass`: under PBKDF2-SHA256(passphrase as UTF-8 NFC, `salt`, `iterations`), 32 bytes;
- `recovery`: under HKDF(32 random bytes of the recovery key, `salt`, info `cloudy private recovery v1`).

**Each `<random>.enc` file:**

| Bytes | What |
|---|---|
| 8 | `CLDYPRV1` |
| 1 | version, 1 |
| 1 | chunk size as a power of two, 20 (1 MiB) |
| 2 | length `m` of the details block, tag included |
| 32 | random salt |
| `m` | details block |
| … | data blocks |

The **file key** is HKDF(folder key, salt, info `cloudy private file v1`). Every block is encrypted under it with the
44 header bytes as additional data and the 12-byte nonce: 7 zero bytes, a 4-byte block number, 1 byte that is 1 for
the last data block and 0 otherwise.
- Block 0, the details: JSON `{name, size, modified, type}`, padded with spaces to a multiple of 256 bytes.
- Blocks 1, 2, …: the content in 1 MiB pieces; the last may be shorter. An empty file has one empty, last block.

A reader must reject a file unless every block decrypts and the content is `size` bytes long.

A **new name** is stored in the database as `{iv,ct}`: the name encrypted under HKDF(folder key, salt, info
`cloudy private name v1`) with the file's salt as additional data.
