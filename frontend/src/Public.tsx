import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { ArrowUp, Download } from 'lucide-react'
import { api, ApiError, errorText, size } from './api'
import { FileMark } from './FileMark'

type Info = { locked: boolean; name: string; is_dir: boolean; size: number; upload_only: boolean }
type Entry = { path: string; name: string; is_dir: boolean; size: number }

/** What someone without an account sees. */
export function Public({ token }: { token: string }) {
  const [info, setInfo] = useState<Info | null>(null)
  const [error, setError] = useState('')
  const [password, setPassword] = useState('')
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
            {info.upload_only ? (
              <Send token={token} />
            ) : (
              <>
                <a className="btn-primary" href={`/api/public/${token}/content`} download>
                  <Download size={16} />
                  {info.is_dir ? 'Download all as zip' : `Download (${size(info.size)})`}
                </a>
                {info.is_dir && <Browse token={token} />}
              </>
            )}
          </>
        )}
      </div>
    </main>
  )
}

function Browse({ token }: { token: string }) {
  const [dir, setDir] = useState('')
  const [entries, setEntries] = useState<Entry[]>([])
  useEffect(() => void api<Entry[]>(`/public/${token}/files?path=${encodeURIComponent(dir)}`).then(setEntries, () => setEntries([])), [token, dir])
  return (
    <ul className="mt-3 max-h-96 overflow-auto border-t border-line">
      {dir && (
        <li>
          <button className="btn my-2" onClick={() => setDir(dir.split('/').slice(0, -1).join('/'))}>
            <ArrowUp size={15} /> Up
          </button>
        </li>
      )}
      {entries.map((n) => (
        <li key={n.path} className="flex items-center gap-2 border-b border-line py-2">
          <FileMark name={n.name} folder={n.is_dir} />
          {n.is_dir ? (
            <button className="min-w-0 flex-1 cursor-pointer truncate text-left font-medium" onClick={() => setDir(n.path)}>
              {n.name}
            </button>
          ) : (
            <a className="min-w-0 flex-1 truncate" href={`/api/public/${token}/content?path=${encodeURIComponent(n.path)}`} download>
              {n.name}
            </a>
          )}
          <span className="text-sm text-muted">{n.is_dir ? '' : size(n.size)}</span>
        </li>
      ))}
    </ul>
  )
}

function Send({ token }: { token: string }) {
  const [sent, setSent] = useState<{ name: string; state: string }[]>([])
  async function send(files: File[]) {
    for (const file of files) {
      setSent((s) => [...s, { name: file.name, state: 'Sending…' }])
      const ok = await fetch(`/api/public/${token}/upload?name=${encodeURIComponent(file.name)}`, { method: 'PUT', body: file }).then(
        (r) => r.ok,
        () => false,
      )
      setSent((s) => s.map((x) => (x.name === file.name && x.state === 'Sending…' ? { ...x, state: ok ? 'Sent' : 'Failed' } : x)))
    }
  }
  return (
    <>
      <p className="mb-2 text-sm text-muted">Add files to this folder. You can't see what is already in it.</p>
      <input type="file" multiple onChange={(e) => send([...(e.target.files ?? [])])} />
      <ul className="mt-2 text-sm">
        {sent.map((s, i) => (
          <li key={i} className="flex gap-2">
            <span className="min-w-0 flex-1 truncate">{s.name}</span>
            <span className={s.state === 'Failed' ? 'text-danger' : 'text-muted'}>{s.state}</span>
          </li>
        ))}
      </ul>
    </>
  )
}
