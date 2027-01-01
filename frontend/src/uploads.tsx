import { RotateCw, Upload as UploadIcon, X } from 'lucide-react'
import { useEffect, useRef, useSyncExternalStore } from 'react'
import * as tus from 'tus-js-client'
import { size } from './api'

export type Item = { key: number; name: string; sent: number; total: number; error?: string; upload: tus.Upload }
/** A file and its path below the folder it is uploaded into. */
export type Picked = { file: File; path: string }
let next = 0

export const picked = (files: Iterable<File>): Picked[] => [...files].map((file) => ({ file, path: file.webkitRelativePath || file.name }))

/** Everything in a drop, including what is inside dropped folders. Empty folders are skipped. */
export async function dropped(data: DataTransfer): Promise<Picked[]> {
  // the entries must be taken before the first await, or the browser forgets them
  const roots = [...data.items].map((i) => i.webkitGetAsEntry()).filter((e): e is FileSystemEntry => !!e)
  const out: Picked[] = []
  async function walk(entry: FileSystemEntry, prefix: string) {
    if (entry.isFile) {
      const file = await new Promise<File>((ok, no) => (entry as FileSystemFileEntry).file(ok, no))
      out.push({ file, path: prefix + entry.name })
      return
    }
    const reader = (entry as FileSystemDirectoryEntry).createReader()
    for (;;) {
      // at most 100 at a time
      const batch = await new Promise<FileSystemEntry[]>((ok, no) => reader.readEntries(ok, no))
      if (!batch.length) break
      for (const child of batch) await walk(child, `${prefix}${entry.name}/`)
    }
  }
  for (const e of roots) await walk(e, '')
  return out
}

// a few at a time: a folder can hold thousands of files
const SLOTS = 3
let running = 0
const waiting: (() => void)[] = []
const free = () => {
  running--
  waiting.shift()?.()
}
const slot = (start: () => void) => {
  const go = () => {
    running++
    start()
  }
  if (running < SLOTS) go()
  else waiting.push(go)
}

// The list lives outside the pages: moving around Cloudy neither hides nor stops what is being sent.
let items: Item[] = []
let finished = 0
const listeners = new Set<() => void>()
const changed = () => listeners.forEach((l) => l())
const subscribe = (l: () => void) => (listeners.add(l), () => void listeners.delete(l))
const patch = (key: number, p: Partial<Item>) => ((items = items.map((i) => (i.key === key ? { ...i, ...p } : i))), changed())
const remove = (key: number) => ((items = items.filter((i) => i.key !== key)), changed())
addEventListener('beforeunload', (e) => items.some((i) => !i.error) && e.preventDefault())

/** Resumable uploads: a dropped connection continues where it stopped, also after reloading and picking the file again. */
export function addUploads(files: Picked[], root: string | null, dir: string) {
  for (const { file, path: relative } of files) {
    const key = next++
    const path = dir ? `${dir}/${relative}` : relative
    let held = false
    const release = () => {
      if (held) free()
      held = false
    }
    const upload = new tus.Upload(file, {
      endpoint: '/api/uploads',
      metadata: { path, modified: String(file.lastModified), ...(root ? { root } : {}) },
      chunkSize: 16 * 1024 * 1024,
      retryDelays: [0, 1000, 3000, 5000, 10000, 20000, 30000, 60000],
      // the same file going to the same place resumes
      fingerprint: async () => `cloudy:${root}:${path}:${file.size}:${file.lastModified}`,
      removeFingerprintOnSuccess: true,
      onProgress: (sent) => patch(key, { sent }),
      onSuccess: () => {
        release()
        finished++
        remove(key)
      },
      onError: (e) => {
        release()
        const response = (e as tus.DetailedError).originalResponse
        const status = response?.getStatus()
        const locked = response?.getBody().includes('view_only')
        const text = locked ? 'That place is view only.' : status === 413 ? 'Not enough space.' : status === 403 ? 'No permission.' : status === 409 ? 'A folder has that name.' : 'Upload failed.'
        patch(key, { error: text })
      },
    })
    const start = () =>
      slot(() => {
        held = true
        upload.findPreviousUploads().then((previous) => {
          if (previous.length) upload.resumeFromPreviousUpload(previous[0])
          upload.start()
        })
      })
    items = [...items, { key, name: relative, sent: 0, total: file.size, upload }]
    changed()
    start()
  }
}

/** Sends one picture or file into an `attachments` folder beside `file`, and answers with the path to write in it. */
export function sendBeside(root: string | null, file: string, data: File) {
  const dot = data.name.lastIndexOf('.')
  const stem = (dot > 0 ? data.name.slice(0, dot) : data.name).replace(/[^\p{L}\p{M}\p{N}_-]+/gu, '-').slice(0, 60)
  const ending = dot > 0 ? data.name.slice(dot).replace(/[^A-Za-z0-9.]/g, '') : ''
  // its own name every time: an upload to a name that is taken would replace that file
  const name = `${stem || 'file'}-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 5)}${ending}`
  const folder = file.split('/').slice(0, -1).join('/')
  return new Promise<string>((done, fail) => {
    new tus.Upload(data, {
      endpoint: '/api/uploads',
      metadata: { path: `${folder ? `${folder}/` : ''}attachments/${name}`, modified: String(Date.now()), ...(root ? { root } : {}) },
      chunkSize: 16 * 1024 * 1024,
      retryDelays: [0, 1000, 3000],
      storeFingerprintForResuming: false,
      onSuccess: () => done(`attachments/${encodeURIComponent(name)}`),
      onError: () => fail(new Error('The file could not be uploaded.')),
    }).start()
  })
}

function cancel(item: Item) {
  // one still waiting for a slot starts later and is aborted straight away
  item.upload.options.onProgress = null
  item.upload.abort(true).catch(() => {})
  remove(item.key)
}
const retry = (item: Item) => {
  patch(item.key, { error: undefined })
  item.upload.start()
}

/** On signing out: stops sending, keeping what arrived so that the same file can carry on later. */
export function stopUploads() {
  for (const item of items) item.upload.abort(false).catch(() => {})
  items = []
  changed()
}

/** Calls `onDone` whenever another file has arrived. */
export function useUploaded(onDone: () => void) {
  const count = useSyncExternalStore(subscribe, () => finished)
  const seen = useRef(count)
  useEffect(() => {
    if (seen.current !== count) {
      seen.current = count
      onDone()
    }
  }, [count, onDone])
}

/** What is being sent, in a corner of every page. */
export function UploadTray() {
  const list = useSyncExternalStore(subscribe, () => items)
  if (!list.length) return null
  const sent = list.reduce((n, i) => n + i.sent, 0)
  const total = list.reduce((n, i) => n + i.total, 0)
  return (
    <aside className="sheet fixed right-3 bottom-20 z-40 w-[min(24rem,calc(100vw-1.5rem))] !shadow-xl md:bottom-4" aria-label="Uploads">
      <p className="flex items-center gap-2 border-b border-line px-3 py-2 text-sm font-medium">
        <UploadIcon size={16} className="text-accent" />
        Uploading {list.length} {list.length === 1 ? 'file' : 'files'}
        <span className="ml-auto text-muted">{total ? Math.floor((sent / total) * 100) : 0}%</span>
      </p>
      <ul className="max-h-48 overflow-auto px-3 py-1 text-sm">
        {list.slice(0, 50).map((u) => (
          <li key={u.key} className="flex items-center gap-2 py-1">
            <div className="min-w-0 flex-1">
              <p className="truncate">{u.name}</p>
              {u.error ? <p className="text-danger">{u.error}</p> : <progress className="block h-1.5 w-full" max={u.total} value={u.sent} />}
              <p className="text-xs text-muted">{u.error ? '' : `${size(u.sent)} of ${size(u.total)}`}</p>
            </div>
            {u.error && (
              <button className="btn-icon" aria-label={`Retry ${u.name}`} onClick={() => retry(u)}>
                <RotateCw size={16} />
              </button>
            )}
            <button className="btn-icon" aria-label={`Cancel ${u.name}`} onClick={() => cancel(u)}>
              <X size={16} />
            </button>
          </li>
        ))}
        {list.length > 50 && <li className="py-1 text-muted">and {list.length - 50} more waiting</li>}
      </ul>
    </aside>
  )
}
