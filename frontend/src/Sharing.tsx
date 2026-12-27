import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { api, errorText, when, type Node, type Perm } from './api'
import { Dialog } from './ui'

type Grant = { id: string; user: string | null; group: string | null; perms: Perm[]; role: string | null }
export type Role = { id: string; name: string; perms: Perm[] }
type Link = { id: string; upload_only: boolean; password: boolean; expires: number | null }

export const ROLES: { name: string; perms: Perm[] }[] = [
  { name: 'Can view (no download)', perms: ['read'] },
  { name: 'Can view', perms: ['read', 'download'] },
  { name: 'Can comment', perms: ['read', 'download', 'comment'] },
  { name: 'Can edit', perms: ['read', 'download', 'comment', 'write'] },
  { name: 'Can manage', perms: ['read', 'download', 'comment', 'write', 'share'] },
]
// by the strongest right held: editing includes commenting, whether or not it was written down
const roleName = (perms: Perm[]) =>
  ROLES[perms.includes('share') ? 4 : perms.includes('write') ? 3 : perms.includes('comment') ? 2 : perms.includes('download') ? 1 : 0].name

/** Who has access to one file or folder. */
export function Sharing({ node, onClose, links = true }: { node: { id: string; name: string } & Partial<Node>; onClose: () => void; links?: boolean }) {
  const [data, setData] = useState<{ grants: Grant[]; links: Link[] }>({ grants: [], links: [] })
  const [people, setPeople] = useState<string[]>([])
  const [groups, setGroups] = useState<string[]>([])
  const [who, setWho] = useState('')
  const [role, setRole] = useState('1')
  const [custom, setCustom] = useState<Role[]>([])
  const [password, setPassword] = useState('')
  const [days, setDays] = useState('')
  const [uploadOnly, setUploadOnly] = useState(false)
  const [made, setMade] = useState('')
  const [error, setError] = useState('')
  const load = useCallback(() => void api<typeof data>(`/nodes/${node.id}/shares`).then(setData, (e) => setError(errorText(e))), [node.id])
  useEffect(() => {
    load()
    api<{ username: string }[]>('/users').then((u) => setPeople(u.map((x) => x.username)), () => {})
    api<{ name: string }[]>('/groups').then((g) => setGroups(g.map((x) => x.name)), () => {})
    api<Role[]>('/roles').then(setCustom, () => {})
  }, [load])
  const run = (p: Promise<unknown>) =>
    p.then(
      () => {
        setError('')
        load()
      },
      (e) => setError(errorText(e)),
    )

  function add(e: FormEvent) {
    e.preventDefault()
    const [kind, name] = who.split(':')
    // a number is a built-in role, anything else a custom one
    run(api(`/nodes/${node.id}/shares`, { [kind]: name, ...(ROLES[Number(role)] ? { perms: ROLES[Number(role)].perms } : { role }) }))
    setWho('')
  }
  function link(e: FormEvent) {
    e.preventDefault()
    run(
      api<{ token: string }>(`/nodes/${node.id}/links`, { upload_only: uploadOnly, password, days: days ? Number(days) : null }).then((r) => {
        setMade(`${location.origin}/#/link/${r.token}`)
        setPassword('')
      }),
    )
  }

  return (
    <Dialog title={`Share “${node.name}”`} onClose={onClose}>
      <form className="flex flex-wrap gap-2" onSubmit={add}>
        <select className="field !w-auto flex-1" aria-label="Person or group" value={who} onChange={(e) => setWho(e.target.value)} required>
          <option value="">Choose a person or group</option>
          {people.map((p) => (
            <option key={p} value={`user:${p}`}>
              {p}
            </option>
          ))}
          {groups.map((g) => (
            <option key={g} value={`group:${g}`}>
              Group: {g}
            </option>
          ))}
        </select>
        <select className="field !w-auto" aria-label="Role" value={role} onChange={(e) => setRole(e.target.value)}>
          {ROLES.map((r, i) => (
            <option key={r.name} value={i}>
              {r.name}
            </option>
          ))}
          {custom.map((r) => (
            <option key={r.id} value={r.id}>
              {r.name}
            </option>
          ))}
        </select>
        <button className="btn">Share</button>
      </form>
      <ul className="mt-2 text-sm">
        {data.grants.map((g) => (
          <li key={g.id} className="flex items-center gap-2 border-b border-line py-1.5">
            <span className="min-w-0 flex-1 truncate">{g.user ?? `Group: ${g.group}`}</span>
            <span className="text-muted">{g.role ?? roleName(g.perms)}</span>
            <button className="btn" onClick={() => run(api(`/grants/${g.id}`, undefined, 'DELETE'))}>
              Remove
            </button>
          </li>
        ))}
      </ul>

      {links && (
        <>
          <h3 className="mt-4 mb-1 font-medium">Public links</h3>
          <form className="flex flex-wrap items-center gap-2" onSubmit={link}>
            <input className="field !w-40" type="password" placeholder="Password (optional)" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />
            <input className="field !w-32" type="number" min={1} max={3650} placeholder="Days valid" value={days} onChange={(e) => setDays(e.target.value)} />
            {node.is_dir && (
              <label className="flex items-center gap-1 text-sm">
                <input type="checkbox" checked={uploadOnly} onChange={(e) => setUploadOnly(e.target.checked)} /> Upload only
              </label>
            )}
            <button className="btn">Create link</button>
          </form>
          {made && (
            <p className="mt-2 rounded-md bg-paper-2 p-2 text-sm break-all">
              Copy it now, it isn't shown again:
              <br />
              <a className="underline" href={made} target="_blank" rel="noreferrer">
                {made}
              </a>
            </p>
          )}
          <ul className="mt-1 text-sm">
            {data.links.map((l) => (
              <li key={l.id} className="flex items-center gap-2 border-b border-line py-1.5">
                <span className="min-w-0 flex-1">
                  {l.upload_only ? 'Upload-only link' : 'Download link'}
                  {l.password && ' · password'}
                  {l.expires && ` · until ${when(l.expires)}`}
                </span>
                <button className="btn" onClick={() => run(api(`/links/${l.id}`, undefined, 'DELETE'))}>
                  Delete
                </button>
              </li>
            ))}
          </ul>
        </>
      )}
      {error && <p className="mt-2 text-sm text-red-600">{error}</p>}
    </Dialog>
  )
}
