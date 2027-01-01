import { lazy, Suspense, useCallback, useEffect, useRef, useState, type FormEvent } from 'react'
import { ArrowUp, Download, Pencil, Upload, X } from 'lucide-react'
import { api, ApiError, errorText, fail, fileKind, handheld, size } from './api'
import { Editor } from './Editor'
import { FileMark } from './FileMark'
import { confirmAsk, Dialog, tell } from './ui'

type Level = 'view' | 'download' | 'upload' | 'contribute' | 'edit' | 'collect'
type Info = { locked: boolean; name: string; is_dir: boolean; size: number; rev: string; access: Level; write: boolean; add: boolean; office: boolean; thumb: boolean }
type Entry = { path: string; name: string; is_dir: boolean; size: number; thumb: boolean; rev: string }
/** A file a visitor may change: where it is, and what they last saw of it. */
type Target = { path: string; name: string; size: number; rev: string }
type Listed = { entries: Entry[]; add: boolean }

const DOCUMENT = /\.(docx?|xlsx?|pptx?|od[tsp]|rtf|txt|csv|pdf)$/i
const at = (path: string) => `path=${encodeURIComponent(path)}`
/** Edited by the document editor when there is one; everything else that is text is edited here. */
const EDITABLE_OFFICE = /\.(docx|xlsx|pptx|pdf)$/i
const MAX_TEXT = 2 * 1024 * 1024
const PDF = /\.pdf$/i
// loaded only when a visitor fills in a PDF
const PdfTools = lazy(() => import('./PdfTools'))

async function replace(token: string, target: Target, body: Blob) {
  const res = await fetch(`/api/public/${token}/replace?${at(target.path)}&rev=${encodeURIComponent(target.rev)}`, { method: 'PUT', body })
  const data = await res.json().catch(() => null)
  if (!res.ok) throw new ApiError(data?.error ?? 'failed')
  return data as { rev: string; size: number }
}

/** What someone without an account sees. */
export function Public({ token }: { token: string }) {
  const [info, setInfo] = useState<Info | null>(null)
  const [error, setError] = useState('')
  const [password, setPassword] = useState('')
  const [editing, setEditing] = useState<string | null>(null)
  const [preview, setPreview] = useState<{ path: string; name: string } | null>(null)
  const [text, setText] = useState<Target | null>(null)
  const [pdf, setPdf] = useState<{ path: string; name: string } | null>(null)
  // counts changes made here, so that what is listed is read again
  const [changed, setChanged] = useState(0)
  const saved = () => (setChanged((n) => n + 1), load())
  const load = useCallback(
    () => void api<Info>(`/public/${token}`).then(setInfo, (e) => setError(e instanceof ApiError && e.code === 'not_found' ? 'This link does not work any more.' : errorText(e))),
    [token],
  )
  useEffect(load, [load])
  const unlock = (e: FormEvent) => {
    e.preventDefault()
    api(`/public/${token}/unlock`, { password }).then(
      () => {
        setError('')
        load()
      },
      (e) => setError(errorText(e)),
    )
  }
  if (editing !== null) return <Editor link={`/public/${token}/office?${at(editing)}`} onBack={() => setEditing(null)} />

  const downloads = info && info.access !== 'view' && info.access !== 'upload'
  /** How a click opens a file here, if it does. */
  const opener = (path: string, name: string, thumb: boolean) =>
    info?.office && DOCUMENT.test(name) ? () => setEditing(path) : thumb ? () => setPreview({ path, name }) : null
  const whole = info && !info.is_dir ? opener('', info.name, info.thumb) : null

  return (
    <main className="mx-auto flex min-h-dvh max-w-2xl flex-col justify-center gap-3 p-4">
      <div className="rounded-xl border border-line bg-paper p-5 shadow-lg">
        <p className="mb-4 flex items-center gap-2 font-semibold">
          <img src="/icon.svg" alt="" className="size-6 rounded-md" /> Cloudy
        </p>
        {error && <p className="text-danger">{error}</p>}
        {info?.locked && (
          <form onSubmit={unlock} className="space-y-2">
            <h1 className="text-lg font-semibold">This link has a password</h1>
            <input className="field" type="password" placeholder="Password" value={password} onChange={(e) => setPassword(e.target.value)} required />
            <button className="btn-primary">Open</button>
          </form>
        )}
        {info && !info.locked && (
          <>
            <h1 className="mb-3 text-xl font-semibold break-words">{info.name}</h1>
            {info.access === 'upload' ? (
              <Send token={token} />
            ) : (
              <>
                {!info.is_dir && info.thumb && <img className="mb-3 max-h-96 w-full object-contain" src={`/api/public/${token}/thumb?size=preview`} alt="" />}
                <div className="flex flex-wrap items-start gap-2">
                  {!info.is_dir && info.write && isText(info.name, info.size) && (
                    <button className="btn-primary" onClick={() => setText({ path: '', name: info.name, size: info.size, rev: info.rev })}>
                      <Pencil size={16} /> Edit text
                    </button>
                  )}
                  {!info.is_dir && info.write && PDF.test(info.name) && (
                    <button className="btn-primary" onClick={() => (info.office && !handheld() ? setEditing('') : setPdf({ path: '', name: info.name }))}>
                      <Pencil size={16} /> Fill in
                    </button>
                  )}
                  {!info.is_dir && info.write && <Replace token={token} target={{ path: '', name: info.name, size: info.size, rev: info.rev }} onDone={saved} />}
                  {whole && info.office && DOCUMENT.test(info.name) && !(info.write && (isText(info.name, info.size) || PDF.test(info.name))) && (
                    <button className="btn-primary" onClick={whole}>
                      {info.write && EDITABLE_OFFICE.test(info.name) ? 'Open and edit' : 'Open'}
                    </button>
                  )}
                  {downloads && (
                    <a className="btn" href={`/api/public/${token}/content`} download>
                      <Download size={16} />
                      {info.is_dir ? 'Download all as zip' : `Download (${size(info.size)})`}
                    </a>
                  )}
                </div>
                {!info.is_dir && !downloads && !whole && <p className="text-sm text-muted">This file has no preview, and this link doesn't allow downloading it.</p>}
                {info.is_dir && <Browse token={token} downloads={!!downloads} opener={opener} onText={setText} onPdf={(n) => (info.office && !handheld() ? setEditing(n.path) : setPdf(n))} changed={changed} onChanged={saved} />}
              </>
            )}
          </>
        )}
      </div>
      {pdf && (
        <div className="fixed inset-0 z-20 flex flex-col overflow-hidden bg-paper">
          <Suspense fallback={<p className="m-auto p-6 text-muted">Loading…</p>}>
            <PdfTools key={pdf.path} visitor={{ token, path: pdf.path, name: pdf.name, onClose: () => setPdf(null), onSaved: saved }} />
          </Suspense>
        </div>
      )}
      {text && <TextEditor token={token} target={text} onClose={() => setText(null)} onSaved={saved} />}
      {preview && (
        <Dialog title={preview.name} onClose={() => setPreview(null)}>
          <img className="w-full rounded-md" src={`/api/public/${token}/thumb?size=preview&${at(preview.path)}`} alt={preview.name} />
        </Dialog>
      )}
    </main>
  )
}

function Browse({
  token,
  downloads,
  opener,
  onText,
  onPdf,
  changed,
  onChanged,
}: {
  token: string
  downloads: boolean
  opener: (path: string, name: string, thumb: boolean) => (() => void) | null
  onText: (target: Target) => void
  onPdf: (target: Target) => void
  changed: number
  onChanged: () => void
}) {
  const [dir, setDir] = useState('')
  const [listed, setListed] = useState<Listed>({ entries: [], add: false })
  const [writable, setWritable] = useState(false)
  const load = useCallback(() => void api<Listed>(`/public/${token}/files?${at(dir)}`).then(setListed, () => setListed({ entries: [], add: false })), [token, dir])
  useEffect(load, [load, changed])
  useEffect(() => void api<Info>(`/public/${token}`).then((i) => setWritable(i.write), () => {}), [token, changed])

  return (
    <div className="mt-3 border-t border-line pt-2">
      {(dir || listed.add) && (
        <div className="mb-1 flex flex-wrap items-start gap-2">
          {dir && (
            <button className="btn" onClick={() => setDir(dir.split('/').slice(0, -1).join('/'))}>
              <ArrowUp size={15} /> Up
            </button>
          )}
          {listed.add && <Send token={token} path={dir} onSent={load} />}
        </div>
      )}
      <ul className="max-h-96 overflow-auto">
        {!listed.entries.length && <li className="py-3 text-sm text-muted">This folder is empty.</li>}
        {listed.entries.map((n) => {
          const edits = writable && !n.is_dir && isText(n.name, n.size)
          const fills = writable && !n.is_dir && PDF.test(n.name)
          const open = n.is_dir ? () => setDir(n.path) : edits ? () => onText(n) : fills ? () => onPdf(n) : opener(n.path, n.name, n.thumb)
          const address = `/api/public/${token}/content?${at(n.path)}`
          return (
            <li key={n.path} className="flex items-center gap-2 border-b border-line py-1.5">
              <FileMark name={n.name} folder={n.is_dir} />
              {open ? (
                <button className={`min-w-0 flex-1 cursor-pointer truncate text-left ${n.is_dir ? 'font-medium' : ''}`} onClick={open}>
                  {n.name}
                </button>
              ) : downloads ? (
                <a className="min-w-0 flex-1 truncate" href={address} download>
                  {n.name}
                </a>
              ) : (
                <span className="min-w-0 flex-1 truncate text-muted" title="No preview, and this link doesn't allow downloading">
                  {n.name}
                </span>
              )}
              <span className="text-sm text-muted">{n.is_dir ? '' : size(n.size)}</span>
              {downloads && !n.is_dir && (
                <a className="btn-icon" href={address} download aria-label={`Download ${n.name}`} title="Download">
                  <Download size={15} />
                </a>
              )}
              {writable && !n.is_dir && <Replace token={token} target={n} onDone={onChanged} small />}
            </li>
          )
        })}
      </ul>
    </div>
  )
}

const isText = (name: string, size: number) => fileKind(name) === 'text' && size <= MAX_TEXT

/** Puts a file from the visitor's device in place of this one's contents. */
function Replace({ token, target, onDone, small }: { token: string; target: Target; onDone: () => void; small?: boolean }) {
  const [busy, setBusy] = useState(false)
  async function send(file: File) {
    if (!(await confirmAsk(`Replace “${target.name}”?`, { body: `Its contents become those of “${file.name}”. The owner keeps the earlier version.`, action: 'Replace' }))) return
    setBusy(true)
    await replace(token, target, file).then(() => (tell(`“${target.name}” is replaced.`), onDone()), fail)
    setBusy(false)
  }
  return (
    <label className={small ? 'btn-icon' : 'btn'} title="Replace with a new version">
      <Upload size={small ? 15 : 16} />
      <span className={small ? 'sr-only' : ''}>{busy ? 'Replacing…' : small ? `Replace ${target.name}` : 'Replace with a new version'}</span>
      <input type="file" hidden disabled={busy} onChange={(e) => (e.target.files?.[0] && void send(e.target.files[0]), (e.target.value = ''))} />
    </label>
  )
}

function TextEditor({ token, target, onClose, onSaved }: { token: string; target: Target; onClose: () => void; onSaved: () => void }) {
  const [text, setText] = useState<string | null>(null)
  const [now, setNow] = useState(target)
  const [dirty, setDirty] = useState(false)
  const [error, setError] = useState('')
  const windows = useRef(false)
  useEffect(() => {
    fetch(`/api/public/${token}/content?${at(target.path)}`, { cache: 'no-store' })
      .then(async (r) => {
        if (!r.ok) throw new Error()
        // anything that isn't UTF-8 would be damaged by saving it back
        const read = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(await r.arrayBuffer())
        windows.current = read.includes('\r\n')
        setText(read)
      })
      .catch(() => setError("This file can't be edited here. It may not be plain UTF-8 text; replace it with a new version instead."))
  }, [token, target.path])
  async function save() {
    // a text box keeps only "\n": put Windows line ends back as they were
    const body = windows.current ? text!.replace(/\r?\n/g, '\r\n') : text!
    await replace(token, now, new Blob([body])).then(
      (r) => {
        setNow({ ...now, ...r })
        setDirty(false)
        setError('')
        onSaved()
      },
      (e) => setError(errorText(e)),
    )
  }
  const close = async () => (!dirty || (await confirmAsk('Close without saving?', { action: 'Close', danger: true }))) && onClose()
  return (
    <div className="fixed inset-0 z-20 flex flex-col bg-paper">
      <div className="flex items-center gap-2 border-b border-line p-2">
        <h2 className="min-w-0 flex-1 truncate font-semibold">{target.name}</h2>
        <button className="btn-primary" disabled={!dirty} onClick={() => void save()}>
          Save
        </button>
        <button className="btn" onClick={() => void close()}>
          Close
        </button>
      </div>
      {error && <p role="alert" className="p-3 text-sm text-danger">{error}</p>}
      {text !== null && <textarea className="min-h-0 flex-1 resize-none bg-paper p-3 font-mono text-sm outline-none" aria-label={`Contents of ${target.name}`} spellCheck={false} value={text} onChange={(e) => (setText(e.target.value), setDirty(true))} />}
    </div>
  )
}

function Send({ token, path = '', onSent }: { token: string; path?: string; onSent?: () => void }) {
  const [sent, setSent] = useState<{ name: string; state: string }[]>([])
  async function send(files: File[]) {
    for (const file of files) {
      setSent((s) => [...s, { name: file.name, state: 'Sending…' }])
      const ok = await fetch(`/api/public/${token}/upload?name=${encodeURIComponent(file.name)}&${at(path)}`, { method: 'PUT', body: file }).then(
        (r) => r.ok,
        () => false,
      )
      setSent((s) => s.map((x) => (x.name === file.name && x.state === 'Sending…' ? { ...x, state: ok ? 'Sent' : 'Failed' } : x)))
      if (ok) onSent?.()
    }
  }
  return (
    <div className="min-w-0">
      {!onSent && <p className="mb-2 text-sm text-muted">Add files to this folder. You can't see what is already in it.</p>}
      <label className="btn">
        <Upload size={15} /> Upload files
        <input type="file" multiple hidden onChange={(e) => (void send([...(e.target.files ?? [])]), (e.target.value = ''))} />
      </label>
      <ul className="mt-1 text-sm">
        {sent.map((s, i) => (
          <li key={i} className="flex gap-2">
            <span className="min-w-0 flex-1 truncate">{s.name}</span>
            <span className={s.state === 'Failed' ? 'text-danger' : 'text-muted'}>{s.state}</span>
            {s.state !== 'Sending…' && (
              <button aria-label="Dismiss" className="cursor-pointer text-muted" onClick={() => setSent((all) => all.filter((_, at) => at !== i))}>
                <X size={13} />
              </button>
            )}
          </li>
        ))}
      </ul>
    </div>
  )
}
