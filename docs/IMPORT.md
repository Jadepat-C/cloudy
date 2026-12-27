# Moving from Nextcloud

The import only reads Nextcloud's data. Keep Nextcloud and its backups until you have checked the result.

**Comes over:** everyone's files and folders with their dates, and shares between people and with groups.
**Does not:** versions and trash, public links (make them again), group folders, comments, calendars, contacts.
Server-side encryption must be turned off and everything decrypted first. Resharing rights are not carried over.

## 1. Prepare
- In Cloudy, create the accounts and groups. Names that differ can be mapped with `--user old=new`.
- Put Nextcloud in maintenance mode, so nothing changes while you copy: `occ maintenance:mode --on`.
- Stop Cloudy: `docker compose stop app`.

## 2. Export the shares (optional)
Run this query on Nextcloud's database and save the result as tab-separated text (`shares.tsv`), one share per line.
Use `mariadb -B -N`, `psql -At -F "$(printf '\t')"` or `sqlite3 -tabs`.

```sql
SELECT s.share_type, s.uid_owner, s.share_with, s.permissions, f.path, s.attributes
FROM oc_share s JOIN oc_filecache f ON f.fileid = s.file_source
WHERE s.share_type <> 2  -- Nextcloud's own bookkeeping rows for group shares
ORDER BY s.id
```

## 3. Try it, then do it
Run these in `deploy/`. `import.yaml` gives the importer read-only access to Nextcloud's data. Its files usually belong
to group 33 (`www-data`); set `NEXTCLOUD_GID` if yours differ.

    export NEXTCLOUD_DATA=/path/to/nextcloud/data
    docker compose -f compose.yaml -f import.yaml run --rm -v "$PWD/shares.tsv:/shares.tsv:ro,z" \
      app import-nextcloud --source /source --shares /shares.tsv --dry-run

Without shares, leave out the `-v` option and `--shares /shares.tsv`.

Run it again without `--dry-run`. Every copied file is compared with its original by SHA-256. Lines starting with `!`
list what did not come over. Then `docker compose start app`.

Running it again is safe: identical files are left alone, a file that is newer in Nextcloud becomes a new version, and
a file that is newer in Cloudy is kept. Shares you removed in Cloudy come back if you pass `--shares` again.

## Google Drive
Copies the files a person **owns** into `Google Drive` in their folder. The Drive is only read.

**Once, by an administrator**, in the [Google Cloud console](https://console.cloud.google.com/):
1. Make a project and enable the **Google Drive API**.
2. Set up the OAuth consent screen (External), and add each person who will import as a **test user**.
3. Make credentials → **OAuth client ID** → *Web application*, with the redirect address shown under
   Account → Import from Google Drive.
4. Paste the client ID and secret there.

Then each person presses **Sign in to Google and import**. Google warns that the app is unverified; that is your own.

- Documents, spreadsheets, slides and drawings arrive as `.docx`, `.xlsx`, `.pptx` and `.png`. Google won't export
  one larger than 10 MB; forms and sites can't be exported. Each is listed as a problem.
- Files merely shared with the person, shortcuts, old versions, comments and sharing are not brought over.
- Running it again copies what is new or changed; a changed file keeps the earlier one as a version. Nothing deleted
  in Drive is deleted here.
- A restart of Cloudy stops an import; start it again.
