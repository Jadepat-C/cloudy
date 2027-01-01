import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { MOVED, useDrop } from './dnd'
import { addUploads, picked, sendBeside, useUploaded } from './uploads'
import { beside } from './md/images'
import { glimpse } from './Glimpse'
import { ChevronLeft, FolderOpen, NotebookPen, Plus, Upload } from 'lucide-react'
import { api, day, errorText, fail, hashFor, type Found } from './api'
import { ask, Empty, tell } from './ui'

// the editor is large and only Notes needs it
const LiveEditor = lazy(() => import('./md/LiveEditor').then((m) => ({ default: m.LiveEditor })))

export function Notes({ id }: { id: string }) {
  const [list, setList] = useState<Found[] | null>(null)
  const load = useCallback(() => void api<Found[]>('/notes').then(setList, fail), [])
  useEffect(load, [load, id])
  useUploaded(load)
  useEffect(() => {
    addEventListener(MOVED, load)
    return () => removeEventListener(MOVED, load)
  }, [load])
  const drop = useDrop(null, 'Notes', 'Notes')
  const input = useRef<HTMLInputElement>(null)
  const create = async () => {
    const name = (await ask('New note', { label: 'Name of the note', action: 'Create' }))?.trim()
    if (name) api<{ id: string }>('/notes', { name }).then((r) => (location.hash = `#/notes/${r.id}`), fail)
  }
  return (
    <div className={`flex min-h-0 flex-1 gap-3 ${drop.over ? 'rounded-md outline-2 outline-accent' : ''}`} {...drop.handlers}>
      <aside className={`${id ? 'hidden md:flex' : 'flex'} sheet w-full shrink-0 flex-col md:w-64`}>
        <button className="btn-primary m-2" onClick={create}>
          <Plus size={16} /> New note
        </button>
        <button className="btn mx-2 mb-2" onClick={() => input.current?.click()}>
          <Upload size={16} /> Upload notes
        </button>
        <input
          ref={input}
          type="file"
          multiple
          hidden
          accept=".md"
          onChange={(e) => {
            const files = e.target.files ?? []
            if (files.length) tell('Uploading to your Notes folder.')
            addUploads(picked(files), null, 'Notes')
            e.target.value = ''
          }}
        />
        <ul className="min-h-0 flex-1 overflow-auto">
          {list?.length === 0 && (
            <Empty icon={NotebookPen} title="No notes yet.">
              This page shows only the .md files in your Notes folder.
            </Empty>
          )}
          {list?.map((n) => (
            <li key={n.id} {...(n.id === id ? {} : glimpse({ ...n, download: true }))}>
              <a href={`#/notes/${n.id}`} className={`block border-b border-line px-3 py-2 ${n.id === id ? 'bg-accent-soft font-medium' : 'hover:bg-paper-2'}`}>
                <span className="block truncate">{n.name.replace(/\.md$/i, '')}</span>
                <span className="text-xs text-muted">{day(n.modified)}</span>
              </a>
            </li>
          ))}
        </ul>
      </aside>
      {id ? (
        <Note key={id} id={id} where={list?.find((n) => n.id === id)} onSaved={load} />
      ) : (
        <div className="sheet hidden flex-1 items-center justify-center text-muted md:flex">Choose a note</div>
      )}
    </div>
  )
}

type Opened = { id: string; name: string; text: string; rev: string; writable: boolean }

function Note({ id, where, onSaved }: { id: string; where?: Found; onSaved: () => void }) {
  const [note, setNote] = useState<Opened | null>(null)
  const [text, setText] = useState('')
  const [status, setStatus] = useState('')
  // what the server has, and the one save in flight
  const saved = useRef({ text: '', rev: '' })
  const latest = useRef('')
  const saving = useRef<Promise<void> | null>(null)
  latest.current = text

  const [retry, setRetry] = useState(0)
  const read = useCallback(() => {
    const before = saved.current
    return api<Opened>(`/notes/${id}`).then((n) => {
        // an answer asked for before a save would bring the old text back
        if (saved.current !== before) return
        // never over words that are not saved yet
        if (latest.current !== saved.current.text) return
        if (n.rev === saved.current.rev) return
        saved.current = { text: n.text, rev: n.rev }
        latest.current = n.text
        setNote(n)
        setText(n.text)
    })
  }, [id])

  const save = useCallback(async () => {
    while (saving.current) await saving.current
    const sending = latest.current
    if (sending === saved.current.text) return
    setStatus('Saving…')
    saving.current = api<{ rev: string; conflict?: boolean; id?: string; name?: string }>(`/notes/${id}`, { text: sending, rev: saved.current.rev }, 'PUT')
      .then((r) => {
        saved.current = { text: sending, rev: r.rev }
        if (r.conflict) {
          tell(`This note was changed somewhere else meanwhile. Your text is kept as “${r.name}”, which is open now.`, { bad: true })
          location.hash = `#/notes/${r.id}`
        } else setStatus('Saved')
        onSaved()
      })
      .catch((e) => {
        setStatus(`Not saved, trying again: ${errorText(e)}`)
        setTimeout(() => setRetry((n) => n + 1), 5000)
      })
      .finally(() => (saving.current = null))
    await saving.current
  }, [id, onSaved])

  useEffect(() => {
    read().catch((e) => setStatus(errorText(e)))
    const timer = setInterval(() => document.visibilityState === 'visible' && read().catch(() => {}), 10000)
    return () => clearInterval(timer)
  }, [read])

  useEffect(() => {
    if (text === saved.current.text) return
    setStatus('…')
    const timer = setTimeout(save, 1500)
    return () => clearTimeout(timer)
  }, [text, retry, save])

  // leaving the note, the tab or the site
  useEffect(() => {
    const warn = (e: BeforeUnloadEvent) => {
      if (latest.current !== saved.current.text) {
        save()
        e.preventDefault()
      }
    }
    const hidden = () => document.visibilityState === 'hidden' && save()
    addEventListener('beforeunload', warn)
    document.addEventListener('visibilitychange', hidden)
    return () => {
      removeEventListener('beforeunload', warn)
      document.removeEventListener('visibilitychange', hidden)
      // the note is off screen now: keep trying, then hand the words back rather than drop them
      void (async () => {
        for (let attempt = 0; attempt < 5; attempt++) {
          await save()
          if (latest.current === saved.current.text) return
          await new Promise((r) => setTimeout(r, 3000))
        }
        ask('A note could not be saved', { value: latest.current, label: 'Text of the note', body: 'Copy the text to keep it.', long: true, action: 'Done' })
      })()
    }
  }, [save])

  const root = where?.root ?? null
  const path = where?.path
  const resolve = useMemo(() => (path === undefined ? undefined : beside(root, path)), [root, path])
  const upload = useMemo(() => (path === undefined ? undefined : (file: File) => sendBeside(root, path, file)), [root, path])
  return (
    <section className="sheet flex min-w-0 flex-1 flex-col">
      <div className="flex min-h-14 items-center gap-2 border-b border-line px-3">
        <a className="btn-icon md:hidden" href="#/notes" aria-label="All notes">
          <ChevronLeft size={18} />
        </a>
        <h2 className="min-w-0 flex-1 truncate font-semibold">{note?.name.replace(/\.md$/i, '')}</h2>
        <span className="text-xs text-muted" role="status">
          {note?.writable === false ? 'You may only read this' : status}
        </span>
        {where && (
          <a className="btn" href={hashFor(where.root, where.path.split('/').slice(0, -1).join('/'))}>
            <FolderOpen size={15} /> Folder
          </a>
        )}
      </div>
      {/* the pictures' folder comes from the list, so wait for it too */}
      {!note || !resolve ? (
        <p className="p-4 text-muted">{status || 'Loading…'}</p>
      ) : (
        <div className="min-h-0 flex-1 overflow-auto">
          <Suspense fallback={<p className="p-4 text-muted">Loading…</p>}>
            <LiveEditor
              value={text}
              onChange={setText}
              readOnly={!note.writable}
              toolbar
              autoFocus={note.writable}
              resolve={resolve}
              upload={upload}
              placeholder="Write in Markdown… paste pictures, type - [ ] for a checklist"
              className="note-editor"
              minHeight={320}
            />
          </Suspense>
        </div>
      )}
    </section>
  )
}
