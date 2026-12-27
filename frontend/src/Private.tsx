// The private folder: encrypted and decrypted here. The key is held in memory only, so reloading the page locks it.
import { useCallback, useEffect, useState, useSyncExternalStore, type FormEvent } from 'react'
import { api, day, errorText, fail, size, type Me } from './api'
import { createKeys, decrypt, details, encrypt, hex, rewrap, sealName, unbase64, unlock, type FolderKey, type Keys } from './private-crypto'
import { Lock, Upload } from 'lucide-react'
import { FileMark } from './FileMark'
import { ask, Card, confirmAsk, Dialog, Empty } from './ui'

const MAX = 1024 ** 3
const IDLE = 15 * 60_000
const SHORT = 12

type Stored = { id: string; name: string; size: number; sealed: string | null; head: string }
type Listing = { keys: string | null; folder: string; files: Stored[] }
type Entry = Stored & { details: Awaited<ReturnType<typeof details>> | null }

// The key and any running work live outside the page, so that leaving it changes neither.
let held: { user: string; key: FolderKey; used: number } | null = null
let job = { busy: false, status: '', finished: 0 }
const listeners = new Set<() => void>()
const changed = () => listeners.forEach((l) => l())
const subscribe = (l: () => void) => (listeners.add(l), () => void listeners.delete(l))
const report = (status: string) => ((job = { ...job, status }), changed())

export function lockPrivate() {
  held = null
  job = { ...job, status: '' }
  changed()
}

// forgets the key after a while without use, but not in the middle of an upload or download
setInterval(() => {
  if (!held) return
  if (job.busy) held.used = Date.now()
  else if (Date.now() - held.used >= IDLE) lockPrivate()
}, 10_000)
for (const kind of ['pointerdown', 'keydown']) addEventListener(kind, () => held && (held.used = Date.now()))
addEventListener('beforeunload', (e) => job.busy && e.preventDefault())

/** One piece of work at a time. It carries on, and stays reported, wherever the person goes in Cloudy. */
async function working(work: () => Promise<string>) {
  if (job.busy) return
  job = { ...job, busy: true }
  changed()
  let status: string
  try {
    status = await work()
  } catch (e) {
    // closing the save window is not a failure
    status = (e as Error).name === 'AbortError' ? '' : 'code' in (e as object) ? errorText(e) : (e as Error).message
  }
  job = { busy: false, status, finished: job.finished + 1 }
  changed()
}

export function Private({ me }: { me: Me }) {
  const [listing, setListing] = useState<Listing | null>(null)
  const key = useSyncExternalStore(subscribe, () => (held?.user === me.username ? held.key : null))
  const { finished } = useSyncExternalStore(subscribe, () => job)

  const load = useCallback(() => api<Listing>('/private').then(setListing, fail), [])
  useEffect(() => void load(), [load, finished])

  const keep = (k: FolderKey) => {
    held = { user: me.username, key: k, used: Date.now() }
    changed()
  }

  if (!crypto.subtle)
    return (
      <Card title="Private folder">
        <p>Your browser only offers encryption over HTTPS. Open Cloudy through its https:// address.</p>
      </Card>
    )
  if (!listing) return <p className="text-muted">Loading…</p>
  const keys = listing.keys ? (JSON.parse(listing.keys) as Keys) : null
  if (!keys) return <SetUp onDone={(k) => (keep(k), load())} />
  if (!key) return <Unlock me={me} keys={keys} onUnlock={keep} onChanged={load} />
  return <Folder me={me} keys={keys} folderKey={key} listing={listing} reload={load} />
}

function SetUp({ onDone }: { onDone: (key: FolderKey) => void }) {
  const [one, setOne] = useState('')
  const [two, setTwo] = useState('')
  const [made, setMade] = useState<Awaited<ReturnType<typeof createKeys>> | null>(null)
  const [typed, setTyped] = useState('')
  const [agreed, setAgreed] = useState(false)
  const [message, setMessage] = useState('')

  const make = async (e: FormEvent) => {
    e.preventDefault()
    if (one.length < SHORT) return setMessage(`Use at least ${SHORT} characters. A few unrelated words work well.`)
    if (one !== two) return setMessage('The two do not match.')
    setMessage('Working…')
    setMade(await createKeys(one))
    setMessage('')
  }
  const finish = async (e: FormEvent) => {
    e.preventDefault()
    if (typed.trim().toLowerCase() !== made!.recovery.split('-').at(-1)) return setMessage('That is not the last group of the recovery key.')
    try {
      await api('/private', { keys: JSON.stringify(made!.keys), create: true })
      onDone(made!.key)
    } catch (err) {
      setMessage(errorText(err))
    }
  }

  return (
    <Card title="Set up a private folder">
      {!made ? (
        <form className="space-y-3" onSubmit={make}>
          <p className="text-sm text-muted">
            Files here are encrypted on this device before they are sent. The server can't read them or their names. That also means no previews, search, sharing or editing, and nobody can reset the passphrase for you.
          </p>
          <input className="field" type="password" aria-label="New passphrase" placeholder="Passphrase" autoComplete="new-password" value={one} onChange={(e) => setOne(e.target.value)} />
          <input className="field" type="password" aria-label="Repeat the passphrase" placeholder="Repeat it" autoComplete="new-password" value={two} onChange={(e) => setTwo(e.target.value)} />
          <button className="btn-primary">Continue</button>
        </form>
      ) : (
        <form className="space-y-3" onSubmit={finish}>
          <p className="text-sm">This is your recovery key. It opens the folder if you forget the passphrase. It is shown only now: write it down or put it in a password manager.</p>
          <p className="rounded-md border border-line bg-paper-2 p-3 text-center font-mono text-sm break-all select-all" data-testid="recovery">
            {made.recovery}
          </p>
          <input className="field" aria-label="Last group of the recovery key" placeholder="Type its last group (8 characters)" value={typed} onChange={(e) => setTyped(e.target.value)} />
          <label className="flex items-start gap-2 text-sm">
            <input type="checkbox" className="mt-1" checked={agreed} onChange={(e) => setAgreed(e.target.checked)} />I understand that if I lose both the passphrase and this key, the files are gone.
          </label>
          <button className="btn-primary" disabled={!agreed}>
            Create the folder
          </button>
        </form>
      )}
      {message && <p className="text-sm">{message}</p>}
    </Card>
  )
}

function Unlock({ me, keys, onUnlock, onChanged }: { me: Me; keys: Keys; onUnlock: (k: FolderKey) => void; onChanged: () => void }) {
  const [secret, setSecret] = useState('')
  const [recovery, setRecovery] = useState(false)
  const [changing, setChanging] = useState(false)
  const [message, setMessage] = useState('')
  const open = async (e: FormEvent) => {
    e.preventDefault()
    setMessage('Unlocking…')
    try {
      onUnlock(await unlock(keys, secret, recovery))
    } catch (err) {
      setMessage((err as Error).message)
    }
  }
  return (
    <Card title="Private folder">
      <form className="space-y-3" onSubmit={open}>
        <input className="field" type={recovery ? 'text' : 'password'} aria-label={recovery ? 'Recovery key' : 'Passphrase'} placeholder={recovery ? 'Recovery key' : 'Passphrase'} autoComplete="off" autoFocus value={secret} onChange={(e) => setSecret(e.target.value)} />
        <button className="btn-primary">Unlock</button>
      </form>
      {message && <p className="text-sm">{message}</p>}
      <button className="block cursor-pointer text-sm underline" onClick={() => (setRecovery(!recovery), setSecret(''), setMessage(''))}>
        {recovery ? 'Use the passphrase' : 'Use the recovery key'}
      </button>
      <button className="block cursor-pointer text-sm underline" onClick={() => setChanging(true)}>
        Set a new passphrase
      </button>
      {changing && <Change me={me} keys={keys} onClose={() => setChanging(false)} onDone={() => (setChanging(false), setSecret(''), setMessage('Passphrase changed.'), onChanged())} />}
    </Card>
  )
}

function Change({ me, keys, onClose, onDone }: { me: Me; keys: Keys; onClose: () => void; onDone: () => void }) {
  const [secret, setSecret] = useState('')
  const [next, setNext] = useState('')
  const [password, setPassword] = useState('')
  const [message, setMessage] = useState('')
  const save = async (e: FormEvent) => {
    e.preventDefault()
    if (next.length < SHORT) return setMessage(`Use at least ${SHORT} characters.`)
    setMessage('Working…')
    try {
      const recovery = secret.replace(/[\s-]/g, '').match(/^[0-9a-f]{64}$/i) !== null
      const changed = await rewrap(keys, secret, recovery, next)
      await api('/private', { keys: JSON.stringify(changed), password })
      onDone()
    } catch (err) {
      setMessage('code' in (err as object) ? errorText(err) : (err as Error).message)
    }
  }
  return (
    <Dialog title="New passphrase" onClose={onClose}>
      <form className="space-y-3" onSubmit={save}>
        <input className="field" type="password" aria-label="Current passphrase or recovery key" placeholder="Current passphrase or recovery key" autoComplete="off" value={secret} onChange={(e) => setSecret(e.target.value)} />
        <input className="field" type="password" aria-label="Passphrase to use from now on" placeholder="New passphrase" autoComplete="new-password" value={next} onChange={(e) => setNext(e.target.value)} />
        {me.has_password && <input className="field" type="password" aria-label="Account password" placeholder="Your account password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} />}
        <button className="btn-primary">Change it</button>
        {message && <p className="text-sm">{message}</p>}
      </form>
    </Dialog>
  )
}

/** Sends one file, block by block. Nothing is kept for later: a new try starts over with a new salt, never the same one. */
async function send(folder: string, key: FolderKey, file: File, progress: (sent: number) => void) {
  const sealed = await encrypt(key, file, { name: file.name, size: file.size, modified: file.lastModified, type: file.type })
  const name = `${hex(crypto.getRandomValues(new Uint8Array(16)))}.enc`
  const tus = { 'tus-resumable': '1.0.0' }
  const made = await fetch('/api/uploads', { method: 'POST', headers: { ...tus, 'upload-length': String(sealed.length), 'upload-metadata': `path ${btoa(`${folder}/${name}`)}` } })
  if (!made.ok) throw new Error('Could not start the upload.')
  const where = made.headers.get('location')!
  let offset = 0
  progress(0)
  for await (const block of sealed.blocks()) {
    const start = offset
    for (let attempt = 0; offset < start + block.length; attempt++) {
      try {
        const response = await fetch(where, { method: 'PATCH', headers: { ...tus, 'upload-offset': String(offset), 'content-type': 'application/offset+octet-stream' }, body: block.subarray(offset - start) })
        if (!response.ok) throw new Error(response.status === 413 ? 'There is not enough room.' : 'Upload failed.')
        offset = Number(response.headers.get('upload-offset'))
      } catch (e) {
        if (attempt >= 4) throw e
        await new Promise((r) => setTimeout(r, 1000 * 2 ** attempt))
        // the same bytes again, from wherever the server got to
        const state = await fetch(where, { method: 'HEAD', headers: tus })
        if (state.ok) offset = Number(state.headers.get('upload-offset'))
      }
    }
    progress(Math.min(offset / sealed.length, 1))
  }
}

type Writable = { write: (d: Uint8Array) => Promise<void>; close: () => Promise<void>; abort: () => Promise<void> }
type SavePicker = (options: { suggestedName: string }) => Promise<{ createWritable: () => Promise<Writable> }>

async function download(folder: string, key: FolderKey, entry: Entry) {
  const name = entry.details!.name.split('/').at(-1)!
  const picker = (window as { showSaveFilePicker?: SavePicker }).showSaveFilePicker
  // asked first, while the click still counts
  const target = picker ? await (await picker({ suggestedName: name })).createWritable() : null
  try {
    const response = await fetch(`/api/content?path=${encodeURIComponent(`${folder}/${entry.name}`)}`, { cache: 'no-store' })
    if (!response.ok) throw new Error('Could not fetch the file.')
    const pieces: Blob[] = []
    await decrypt(key, response.body!, async (piece) => {
      if (target) await target.write(piece)
      else pieces.push(new Blob([piece]))
    })
    if (target) return await target.close()
    // only ever saved, never opened: a page or picture from here would run as part of Cloudy, next to the key
    const link = document.createElement('a')
    link.href = URL.createObjectURL(new Blob(pieces, { type: 'application/octet-stream' }))
    link.download = name
    link.click()
    setTimeout(() => URL.revokeObjectURL(link.href), 60_000)
  } catch (e) {
    // closing would leave a damaged file looking finished
    await target?.abort()
    throw e
  }
}

function Folder({ me, keys, folderKey, listing, reload }: { me: Me; keys: Keys; folderKey: FolderKey; listing: Listing; reload: () => void }) {
  const [entries, setEntries] = useState<Entry[] | null>(null)
  const { busy, status } = useSyncExternalStore(subscribe, () => job)
  const [changing, setChanging] = useState(false)

  useEffect(() => {
    let gone = false
    Promise.all(
      listing.files.map(async (f) => ({ ...f, details: await details(folderKey, unbase64(f.head), f.sealed).catch(() => null) })),
    ).then((all) => !gone && setEntries(all.sort((a, b) => (a.details?.name ?? a.name).localeCompare(b.details?.name ?? b.name))))
    return () => {
      gone = true
    }
  }, [listing, folderKey])

  const upload = (files: File[]) =>
    working(async () => {
      const tooBig = files.filter((f) => f.size > MAX)
      for (const [i, file] of files.filter((f) => f.size <= MAX).entries()) {
        await send(listing.folder, folderKey, file, (part) => report(`Encrypting and sending ${file.name} (${i + 1}): ${Math.floor(part * 100)}%`))
      }
      return tooBig.length ? `Left out, over 1 GB: ${tooBig.map((f) => f.name).join(', ')}` : 'Uploaded.'
    })

  const rename = async (entry: Entry) => {
    const name = (await ask('Rename', { value: entry.details!.name, label: 'New name', body: 'A “/” makes a folder.', action: 'Rename', stem: true }))?.trim()
    if (name) working(async () => (await api(`/private/${entry.id}`, { sealed: await sealName(folderKey, entry.details!.salt, name) }, 'PUT'), 'Renamed.'))
  }

  const remove = async (entry: Entry) => {
    const name = entry.details?.name ?? entry.name
    if (await confirmAsk(`Move “${name}” to the trash?`, { action: 'Move to trash' })) working(async () => (await api('/trash', { path: `${listing.folder}/${entry.name}`, root: null }), 'Moved to the trash, still encrypted.'))
  }

  return (
    <div className="sheet flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-14 flex-wrap items-center gap-2 border-b border-line px-4 py-2">
        <h1 className="flex-1 text-xl font-semibold">Private folder</h1>
        <label className={`btn-primary ${busy ? 'pointer-events-none opacity-50' : ''}`}>
          <Upload size={16} /> Upload
          <input type="file" multiple hidden onChange={(e) => (upload([...(e.target.files ?? [])]), (e.target.value = ''))} />
        </label>
        <button className="btn" onClick={() => setChanging(true)}>
          Passphrase
        </button>
        <button className="btn" disabled={busy} onClick={lockPrivate}>
          <Lock size={15} /> Lock
        </button>
        <p className="w-full text-sm text-muted" role="status">
          {status || 'Encrypted on this device. A file may be up to 1 GB.'}
        </p>
      </div>
      {!entries ? (
        <p className="p-4 text-muted">Reading…</p>
      ) : entries.length === 0 ? (
        <Empty icon={Lock} title="Nothing here yet.">
          Upload from this device. A file that is already elsewhere in Cloudy stays in its versions and trash until you delete those.
        </Empty>
      ) : (
        <ul className="min-h-0 flex-1 overflow-auto">
          {entries.map((e) => (
            <li key={e.id} className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-2">
              <FileMark name={e.details?.name ?? ''} />
              <span className="min-w-0 flex-1 basis-40 break-all">{e.details ? e.details.name : <span className="text-danger">{e.name}: not encrypted, or damaged</span>}</span>
              {e.details && <span className="text-sm text-muted">{day(e.details.modified)}</span>}
              <span className="w-16 text-right text-sm text-muted">{size(e.details?.size ?? e.size)}</span>
              {e.details && (
                <>
                  <button className="btn" disabled={busy} onClick={() => working(async () => (report('Decrypting…'), await download(listing.folder, folderKey, e), 'Saved.'))}>
                    Download
                  </button>
                  <button className="btn" disabled={busy} onClick={() => rename(e)}>
                    Rename
                  </button>
                </>
              )}
              <button className="btn text-danger" disabled={busy} onClick={() => remove(e)}>
                Delete
              </button>
            </li>
          ))}
        </ul>
      )}
      {changing && <Change me={me} keys={keys} onClose={() => setChanging(false)} onDone={() => (setChanging(false), report('Passphrase changed.'), reload())} />}
    </div>
  )
}
