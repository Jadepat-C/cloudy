import MarkdownIt from 'markdown-it'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { api, errorText, fail, hashFor, when, type Found } from './api'

// no raw HTML, and markdown-it refuses javascript: and data: links by itself
const markdown = new MarkdownIt({ html: false, linkify: true, breaks: true })

export function Notes({ id }: { id: string }) {
  const [list, setList] = useState<Found[] | null>(null)
  const load = useCallback(() => void api<Found[]>('/notes').then(setList, fail), [])
  useEffect(load, [load, id])
  const create = () => {
    const name = prompt('Name of the note')?.trim()
    if (name) api<{ id: string }>('/notes', { name }).then((r) => (location.hash = `#/notes/${r.id}`), fail)
  }
  return (
    <div className="flex min-h-0 flex-1 gap-3">
      <aside className={`${id ? 'hidden md:flex' : 'flex'} w-full flex-col rounded-xl border border-line bg-paper shadow md:w-64`}>
        <button className="btn-primary m-2" onClick={create}>
          New note
        </button>
        <ul className="min-h-0 flex-1 overflow-auto">
          {list?.length === 0 && <p className="p-4 text-center text-sm text-muted">No notes yet. Any .md file shows up here.</p>}
          {list?.map((n) => (
            <li key={n.id}>
              <a href={`#/notes/${n.id}`} className={`block border-b border-line px-3 py-2 ${n.id === id ? 'bg-paper-2' : 'hover:bg-paper-2'}`}>
                <span className="block truncate">{n.name.replace(/\.md$/i, '')}</span>
                <span className="text-xs text-muted">{when(n.modified)}</span>
              </a>
            </li>
          ))}
        </ul>
      </aside>
      {id ? (
        <Note key={id} id={id} where={list?.find((n) => n.id === id)} onSaved={load} />
      ) : (
        <div className="hidden flex-1 items-center justify-center rounded-xl border border-line bg-paper text-muted shadow md:flex">Choose a note</div>
      )}
    </div>
  )
}

type Opened = { id: string; name: string; text: string; rev: string; writable: boolean }

function Note({ id, where, onSaved }: { id: string; where?: Found; onSaved: () => void }) {
  const [note, setNote] = useState<Opened | null>(null)
  const [text, setText] = useState('')
  const [status, setStatus] = useState('')
  const [preview, setPreview] = useState(false)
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
          alert(`This note was changed somewhere else meanwhile. Your text is kept as “${r.name}”, which opens now.`)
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
        prompt('A note could not be saved. Copy its text to keep it:', latest.current)
      })()
    }
  }, [save])

  const html = useMemo(() => (preview || (note && !note.writable) ? markdown.render(text) : ''), [preview, note, text])
  return (
    <section className="flex min-w-0 flex-1 flex-col rounded-xl border border-line bg-paper shadow">
      <div className="flex items-center gap-2 border-b border-line p-2">
        <a className="btn md:hidden" href="#/notes">
          ‹
        </a>
        <h2 className="min-w-0 flex-1 truncate font-semibold">{note?.name.replace(/\.md$/i, '')}</h2>
        <span className="text-xs text-muted" role="status">
          {note?.writable === false ? 'You may only read this' : status}
        </span>
        {where && (
          <a className="btn" href={hashFor(where.root, where.path.split('/').slice(0, -1).join('/'))}>
            Folder
          </a>
        )}
        {note?.writable && (
          <button className="btn" onClick={() => setPreview(!preview)}>
            {preview ? 'Edit' : 'Preview'}
          </button>
        )}
      </div>
      {!note ? (
        <p className="p-4 text-muted">{status || 'Loading…'}</p>
      ) : preview || !note.writable ? (
        <div className="note min-h-0 flex-1 overflow-auto p-4" dangerouslySetInnerHTML={{ __html: html }} />
      ) : (
        <textarea className="min-h-0 flex-1 resize-none bg-transparent p-4 font-mono text-sm outline-none" aria-label="Note text" value={text} onChange={(e) => setText(e.target.value)} autoFocus />
      )}
    </section>
  )
}
