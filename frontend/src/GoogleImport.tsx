import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { api, fail } from './api'
import { Field, PasswordInput } from './elements'
import { Card, useAction } from './ui'

type Progress = { running: boolean; found: number; copied: number; already_there: number; problems: string[] }
type Status = { configured: boolean; progress: Progress | null; client_id: string | null; redirect_uri: string }

export function GoogleImport({ admin }: { admin: boolean }) {
  const [status, setStatus] = useState<Status | null>(null)
  const [id, setId] = useState('')
  const [secret, setSecret] = useState('')
  const [editing, setEditing] = useState(false)
  const { message, run } = useAction()
  const load = useCallback(() => void api<Status>('/import/google').then(setStatus, fail), [])
  useEffect(load, [load])
  useEffect(() => {
    if (!status?.progress?.running) return
    const timer = setInterval(load, 2000)
    return () => clearInterval(timer)
  }, [status?.progress?.running, load])
  if (!status || (!status.configured && !admin)) return null
  const p = status.progress
  const save = (e: FormEvent) => {
    e.preventDefault()
    run(async () => {
      await api('/import/google/client', { client_id: id, client_secret: secret })
      setSecret('')
      setEditing(false)
      load()
      return 'Saved.'
    })
  }
  return (
    <Card title="Import from Google Drive">
      <p className="text-sm text-muted">Copies the files you own into “Google Drive” in My files. Your Drive is only read. Run it again to bring over what has changed.</p>
      {status.configured && (
        <button className="btn-primary" disabled={p?.running} onClick={() => run(async () => (location.assign((await api<{ url: string }>('/import/google', {})).url), ''))}>
          {p?.running ? 'Importing…' : 'Sign in to Google and import'}
        </button>
      )}
      {p && (
        <div className="text-sm" role="status">
          <p>
            {p.running ? 'Working' : 'Finished'}: {p.copied} copied, {p.already_there} already here, of {p.found} files.
          </p>
          <ul className="max-h-48 overflow-auto text-danger">
            {p.problems.map((t, i) => (
              <li key={i}>{t}</li>
            ))}
          </ul>
        </div>
      )}
      {admin &&
        (editing || !status.configured ? (
          <form className="space-y-3" onSubmit={save}>
            <p className="text-sm break-words text-muted">
              Needs an OAuth client of type “Web application” from the Google Cloud console, with this redirect address: <code>{status.redirect_uri}</code> (see docs/IMPORT.md).
            </p>
            <Field label="Client ID">
              <input className="field" aria-label="Google client ID" value={id} onChange={(e) => setId(e.target.value)} />
            </Field>
            <Field label="Client secret">
              <PasswordInput aria-label="Google client secret" autoComplete="off" value={secret} onChange={(e) => setSecret(e.target.value)} />
            </Field>
            <button className="btn">Save Google client</button>
          </form>
        ) : (
          <button className="block cursor-pointer text-sm underline" onClick={() => (setId(status.client_id ?? ''), setEditing(true))}>
            Change the Google client
          </button>
        ))}
      {message && <p className="text-sm">{message}</p>}
    </Card>
  )
}
