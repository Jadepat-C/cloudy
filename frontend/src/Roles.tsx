import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { api, fail, type Perm } from './api'
import type { Role } from './Sharing'
import { Pencil, Trash2 } from 'lucide-react'
import { Field, IconButton, Row, Rows, Switch } from './elements'
import { useAction, confirmAsk } from './ui'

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
    <div className="max-w-3xl space-y-4">
      <p className="text-sm text-muted">Roles offered when sharing, besides view, comment, edit, manage and admin. Changing a role changes what everyone who has it can do.</p>
      <form className="sheet space-y-3 p-4" onSubmit={submit}>
        <Field label="Role name">
          <input className="field max-w-xs" value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} required />
        </Field>
        <div className="grid gap-x-4 gap-y-2 sm:grid-cols-2">
          <Switch checked disabled onChange={() => {}}>
            View
          </Switch>
          {RIGHTS.map(([right, text]) => (
            <Switch key={right} checked={form.perms.includes(right)} onChange={(on) => setForm({ ...form, perms: on ? [...form.perms, right] : form.perms.filter((p) => p !== right) })}>
              {text}
            </Switch>
          ))}
        </div>
        <div className="flex gap-2">
          <button className="btn-primary">{form.id ? 'Save role' : 'Add role'}</button>
          {form.id && (
            <button type="button" className="btn" onClick={() => setForm(blank)}>
              Cancel
            </button>
          )}
        </div>
      </form>
      {message && <p className="text-sm">{message}</p>}
      <Rows empty="No roles of your own yet.">
        {roles.map((r) => (
          <Row key={r.id} title={r.name} sub={label(r.perms)}>
            <IconButton icon={Pencil} label={`Edit ${r.name}`} onClick={() => setForm(r)} />
            <IconButton
              icon={Trash2}
              danger
              label={`Delete ${r.name}`}
              onClick={async () => (await confirmAsk(`Delete the role ${r.name}?`, { body: 'People who have it keep their access.', action: 'Delete', danger: true })) && run(async () => (await api(`/admin/roles/${r.id}`, undefined, 'DELETE'), load(), 'Deleted.'))}
            />
          </Row>
        ))}
      </Rows>
    </div>
  )
}
