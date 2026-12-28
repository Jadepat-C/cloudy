import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { api, fail, type Perm } from './api'
import type { Role } from './Sharing'
import { Card, useAction, confirmAsk } from './ui'

const RIGHTS: [Perm, string][] = [
  ['download', 'Download'],
  ['comment', 'Comment'],
  ['write', 'Change what is in files'],
  ['manage', 'Add, rename, move and delete'],
  ['share', 'Share with others'],
]
const blank = { id: '', name: '', perms: ['read'] as Perm[] }

/** For administrators: roles of their own, offered when sharing. */
export function Roles() {
  const [roles, setRoles] = useState<Role[]>([])
  const [form, setForm] = useState(blank)
  const { message, run } = useAction()
  const load = useCallback(() => void api<Role[]>('/roles').then(setRoles, fail), [])
  useEffect(load, [load])
  const submit = (e: FormEvent) => {
    e.preventDefault()
    run(async () => {
      await api('/admin/roles', { ...form, id: form.id || null })
      setForm(blank)
      load()
      return 'Saved.'
    })
  }
  const label = (perms: Perm[]) => ['View', ...RIGHTS.filter(([p]) => perms.includes(p)).map((r) => r[1].toLowerCase())].join(', ')
  return (
    <Card title="Sharing roles">
      <p className="text-sm text-muted">Besides view, comment, edit, manage and admin. Changing a role changes what everyone who has it can do.</p>
      <ul className="text-sm">
        {roles.map((r) => (
          <li key={r.id} className="flex items-center gap-2 border-b border-line py-1.5">
            <span className="min-w-0 flex-1">
              {r.name} <span className="text-muted">{label(r.perms)}</span>
            </span>
            <button className="btn" onClick={() => setForm(r)}>
              Edit
            </button>
            <button className="btn" onClick={async () => (await confirmAsk(`Delete the role ${r.name}?`, { body: 'People who have it keep their access.', action: 'Delete', danger: true })) && run(async () => (await api(`/admin/roles/${r.id}`, undefined, 'DELETE'), load(), 'Deleted.'))}>
              Delete
            </button>
          </li>
        ))}
      </ul>
      <form className="space-y-3" onSubmit={submit}>
        <input className="field" placeholder="Role name" value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} required />
        <div className="flex flex-wrap gap-3 text-sm">
          <label className="flex items-center gap-1">
            <input type="checkbox" checked disabled /> View
          </label>
          {RIGHTS.map(([right, text]) => (
            <label key={right} className="flex items-center gap-1">
              <input type="checkbox" checked={form.perms.includes(right)} onChange={(e) => setForm({ ...form, perms: e.target.checked ? [...form.perms, right] : form.perms.filter((p) => p !== right) })} />
              {text}
            </label>
          ))}
        </div>
        <button className="btn">{form.id ? 'Save role' : 'Add role'}</button>
      </form>
      {message && <p className="text-sm">{message}</p>}
    </Card>
  )
}
