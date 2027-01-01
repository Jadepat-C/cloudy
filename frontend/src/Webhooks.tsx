import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { api, fail } from './api'
import { Plus, Send, Trash2 } from 'lucide-react'
import { IconButton, Row, Rows } from './elements'
import { useAction } from './ui'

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
    <div className="max-w-3xl space-y-4">
      <p className="text-sm text-muted">Tell another program when files you can see change. Messages are signed; see docs/WEBHOOKS.md.</p>
      <form className="flex gap-2" onSubmit={submit}>
        <input className="field min-w-0 max-w-md flex-1" type="url" placeholder="https://…" aria-label="Webhook address" value={url} onChange={(e) => setUrl(e.target.value)} required />
        <button className="btn-primary">
          <Plus size={15} aria-hidden /> Add webhook
        </button>
      </form>
      {secret && (
        <p className="rounded-md bg-paper-2 p-2 text-sm break-all">
          Signing secret, shown only now: <code>{secret}</code>
        </p>
      )}
      {message && <p className="text-sm">{message}</p>}
      <Rows empty="No webhooks yet.">
        {hooks.map((h) => (
          <Row key={h.id} title={h.url} sub={h.last_result}>
            <button type="button" className="btn btn-sm" onClick={() => run(async () => (await api<{ result: string }>(`/admin/webhooks/${h.id}/test`, {})).result)}>
              <Send size={13} aria-hidden /> Test
            </button>
            <IconButton icon={Trash2} danger label={`Remove ${h.url}`} onClick={() => run(async () => (await api(`/admin/webhooks/${h.id}`, undefined, 'DELETE'), load(), 'Removed.'))} />
          </Row>
        ))}
      </Rows>
    </div>
  )
}
