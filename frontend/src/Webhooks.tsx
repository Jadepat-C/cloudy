import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { api, fail } from './api'
import { Card, useAction } from './ui'

type Hook = { id: string; url: string; last_result: string | null }

/** For administrators: addresses told about changes to the files they can see. */
export function Webhooks() {
  const [hooks, setHooks] = useState<Hook[]>([])
  const [url, setUrl] = useState('')
  const [secret, setSecret] = useState('')
  const { message, run } = useAction()
  const load = useCallback(() => void api<Hook[]>('/admin/webhooks').then(setHooks, fail), [])
  useEffect(load, [load])
  const submit = (e: FormEvent) => {
    e.preventDefault()
    run(async () => {
      setSecret((await api<{ secret: string }>('/admin/webhooks', { url })).secret)
      setUrl('')
      load()
      return ''
    })
  }
  return (
    <Card title="Webhooks">
      <p className="text-sm text-muted">Tell another program when files you can see change. Messages are signed; see docs/WEBHOOKS.md.</p>
      <ul className="text-sm">
        {hooks.map((h) => (
          <li key={h.id} className="flex flex-wrap items-center gap-2 border-b border-line py-1.5">
            <span className="min-w-0 flex-1 break-all">
              {h.url} <span className="text-muted">{h.last_result}</span>
            </span>
            <button className="btn" onClick={() => run(async () => (await api<{ result: string }>(`/admin/webhooks/${h.id}/test`, {})).result)}>
              Test
            </button>
            <button className="btn" onClick={() => run(async () => (await api(`/admin/webhooks/${h.id}`, undefined, 'DELETE'), load(), 'Removed.'))}>
              Remove
            </button>
          </li>
        ))}
      </ul>
      <form className="flex gap-2" onSubmit={submit}>
        <input className="field" type="url" placeholder="https://…" aria-label="Webhook address" value={url} onChange={(e) => setUrl(e.target.value)} required />
        <button className="btn whitespace-nowrap">Add webhook</button>
      </form>
      {secret && (
        <p className="rounded-md bg-paper-2 p-2 text-sm break-all">
          Signing secret, shown only now: <code>{secret}</code>
        </p>
      )}
      {message && <p className="text-sm">{message}</p>}
    </Card>
  )
}
