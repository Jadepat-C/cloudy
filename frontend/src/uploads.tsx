import { useCallback, useState } from 'react'
import * as tus from 'tus-js-client'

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

/** Resumable uploads: a dropped connection continues where it stopped, also after reloading and picking the file again. */
export function useUploads(onDone: () => void) {
  const [items, setItems] = useState<Item[]>([])
  const patch = (key: number, p: Partial<Item>) => setItems((list) => list.map((i) => (i.key === key ? { ...i, ...p } : i)))
  const drop = (key: number) => setItems((list) => list.filter((i) => i.key !== key))

  const add = useCallback(
    (files: Picked[], root: string | null, dir: string) => {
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
            drop(key)
            onDone()
          },
          onError: (e) => {
            release()
            const status = (e as tus.DetailedError).originalResponse?.getStatus()
            const text = status === 413 ? 'Not enough space.' : status === 403 ? 'No permission.' : status === 409 ? 'A folder has that name.' : 'Upload failed.'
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
        setItems((list) => [...list, { key, name: relative, sent: 0, total: file.size, upload }])
        start()
      }
    },
    [onDone],
  )

  const cancel = (item: Item) => {
    // one still waiting for a slot starts later and is aborted straight away
    item.upload.options.onProgress = null
    item.upload.abort(true).catch(() => {})
    drop(item.key)
  }
  const retry = (item: Item) => {
    patch(item.key, { error: undefined })
    item.upload.start()
  }
  return { items, add, cancel, retry }
}
