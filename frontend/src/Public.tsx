import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { ArrowUp, Download, FolderPlus, Pencil, Trash2, Upload, X } from 'lucide-react'
import { api, ApiError, errorText, fail, size } from './api'
import { Editor } from './Editor'
import { FileMark } from './FileMark'
import { ask, confirmAsk, Dialog } from './ui'

type Level = 'view' | 'download' | 'upload' | 'contribute' | 'edit'
type Info = { locked: boolean; name: string; is_dir: boolean; size: number; access: Level; write: boolean; office: boolean; thumb: boolean; held: boolean }
type Entry = { path: string; name: string; is_dir: boolean; size: number; thumb: boolean; held: boolean }
type Listed = { entries: Entry[]; write: boolean }

const DOCUMENT = /\.(docx?|xlsx?|pptx?|od[tsp]|rtf|txt|csv|pdf)$/i
const at = (path: string) => `path=${encodeURIComponent(path)}`

/** What someone without an account sees. */
export function Public({ token }: { token: string }) {
  const [info, setInfo] = useState<Info | null>(null)
  const [error, setError] = useState('')
  const [password, setPassword] = useState('')
  const [editing, setEditing] = useState<string | null>(null)
  const [preview, setPreview] = useState<{ path: string; name: string } | null>(null)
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
                <div className="flex flex-wrap gap-2">
                  {whole && info.office && DOCUMENT.test(info.name) && (
                    <button className="btn-primary" onClick={whole}>
                      {info.write ? 'Open and edit' : 'Open'}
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
                {info.is_dir && <Browse token={token} access={info.access} downloads={!!downloads} opener={opener} />}
              </>
            )}
          </>
        )}
      </div>
      {preview && (
        <Dialog title={preview.name} onClose={() => setPreview(null)}>
          <img className="w-full rounded-md" src={`/api/public/${token}/thumb?size=preview&${at(preview.path)}`} alt={preview.name} />
        </Dialog>
      )}
    </main>
  )
}

function Browse({ token, access, downloads, opener }: { token: string; access: Level; downloads: boolean; opener: (path: string, name: string, thumb: boolean) => (() => void) | null }) {
  const [dir, setDir] = useState('')
  const [listed, setListed] = useState<Listed>({ entries: [], write: false })
  const load = useCallback(() => void api<Listed>(`/public/${token}/files?${at(dir)}`).then(setListed, () => setListed({ entries: [], write: false })), [token, dir])
  useEffect(load, [load])
  const changes = access === 'edit' && listed.write
  const act = (what: string, body: object) => api(`/public/${token}/${what}`, body).then(load, fail)

  async function rename(n: Entry) {
    const name = await ask('Rename', { value: n.name, action: 'Rename', stem: !n.is_dir })
    if (name && name !== n.name) await act('rename', { path: n.path, name })
  }
  async function remove(n: Entry) {
    if (await confirmAsk(`Delete “${n.name}”?`, { body: 'It goes to the owner’s trash.', action: 'Delete', danger: true })) await act('delete', { path: n.path })
  }
  async function folder() {
    const name = await ask('New folder', { action: 'Create' })
    if (name) await act('folder', { path: dir, name })
  }

  return (
    <div className="mt-3 border-t border-line pt-2">
      {(dir || listed.write) && (
        <div className="mb-1 flex flex-wrap items-start gap-2">
          {dir && (
            <button className="btn" onClick={() => setDir(dir.split('/').slice(0, -1).join('/'))}>
              <ArrowUp size={15} /> Up
            </button>
          )}
          {listed.write && <Send token={token} path={dir} onSent={load} />}
          {changes && (
            <button className="btn" onClick={() => void folder()}>
              <FolderPlus size={15} /> New folder
            </button>
          )}
        </div>
      )}
      <ul className="max-h-96 overflow-auto">
        {!listed.entries.length && <li className="py-3 text-sm text-muted">This folder is empty.</li>}
        {listed.entries.map((n) => {
          const open = n.is_dir ? () => setDir(n.path) : opener(n.path, n.name, n.thumb)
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
              {changes && !n.held && (
                <>
                  <button className="btn-icon" aria-label={`Rename ${n.name}`} title="Rename" onClick={() => void rename(n)}>
                    <Pencil size={15} />
                  </button>
                  <button className="btn-icon" aria-label={`Delete ${n.name}`} title="Delete" onClick={() => void remove(n)}>
                    <Trash2 size={15} />
                  </button>
                </>
              )}
            </li>
          )
        })}
      </ul>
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
