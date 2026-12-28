import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { Copy, Eye, Link2, Trash2, Users, X } from 'lucide-react'
import { api, errorText, when, type Node, type Perm } from './api'
import { Choice, type Option } from './Choice'
import { Dialog, tell } from './ui'

type Grant = { id: string; user: string | null; group: string | null; perms: Perm[]; role: string | null }
export type Role = { id: string; name: string; perms: Perm[] }
type Link = { id: string; access: string; name: string; password: boolean; expires: number | null }

export const ROLES: { name: string; perms: Perm[] }[] = [
  { name: 'Can view (no download)', perms: ['read'] },
  { name: 'Can view', perms: ['read', 'download'] },
  { name: 'Can comment', perms: ['read', 'download', 'comment'] },
  { name: 'Can edit', perms: ['read', 'download', 'comment', 'write'] },
  { name: 'Can manage', perms: ['read', 'download', 'comment', 'write', 'manage'] },
  { name: 'Admin', perms: ['read', 'download', 'comment', 'write', 'manage', 'share'] },
]
const ABOUT = [
  'See files in the browser. No download button and no changes.',
  'See and download. No changes.',
  'See, download and leave comments in documents.',
  'Also change what is inside files. No adding, renaming, moving or deleting.',
  'Also add, rename, move and delete.',
  'All of “Can manage”, and share with others and make public links; in team folders also lock and delete for good. Admin of this item only, not of Cloudy.',
]
const RIGHTS: Record<Perm, string> = { read: 'see', download: 'download', comment: 'comment', write: 'change what is in files', manage: 'add, rename, move and delete', share: 'share' }

/** What a public link can allow, for this item. */
function levels(node: { name: string; is_dir?: boolean }): Option[] {
  const change = node.is_dir ? 'See, download and change what is inside files. Nothing is added, renamed or deleted.' : 'See, download and change what is in this file. Earlier versions are kept.'
  return [
    { value: 'view', label: 'View only', about: 'Look in the browser. No download button.' },
    { value: 'download', label: 'View and download', about: 'Look and download. No changes.' },
    ...(node.is_dir
      ? [
          { value: 'contribute', label: 'Download and upload', about: 'See, download and add files. Can’t change or delete anything.' },
          { value: 'upload', label: 'Upload only', about: 'Add files. Can’t see what’s inside.' },
          { value: 'collect', label: 'Fill in and upload', about: 'Fill in the documents here and add files. Nothing is renamed or deleted. Everyone with this link sees and can change everything in the folder.' },
        ]
      : []),
    { value: 'edit', label: 'Can edit', about: `${change} Anyone with the link can do this.` },
  ]
}
// by the strongest right held: editing includes commenting, whether or not it was written down
const roleIndex = (perms: Perm[]) => (perms.includes('share') ? 5 : perms.includes('manage') ? 4 : perms.includes('write') ? 3 : perms.includes('comment') ? 2 : perms.includes('download') ? 1 : 0)

type Who = { kind: 'user' | 'group'; name: string }

function Face({ who }: { who: Who }) {
  return (
    <span className="flex size-8 shrink-0 items-center justify-center rounded-full bg-lane text-xs font-semibold" aria-hidden>
      {who.kind === 'group' ? <Users size={15} /> : who.name.slice(0, 2).toUpperCase()}
    </span>
  )
}

/** Who has access to one file or folder. */
export function Sharing({ node, onClose, links = true }: { node: { id: string; name: string } & Partial<Node>; onClose: () => void; links?: boolean }) {
  const [data, setData] = useState<{ grants: Grant[]; links: Link[] } | null>(null)
  const [people, setPeople] = useState<Who[]>([])
  const [groups, setGroups] = useState<Who[]>([])
  const [tab, setTab] = useState<'people' | 'link'>('people')
  const [typed, setTyped] = useState('')
  const [chosen, setChosen] = useState<Who | null>(null)
  const [role, setRole] = useState('1')
  const [custom, setCustom] = useState<Role[]>([])
  const [password, setPassword] = useState('')
  const [days, setDays] = useState('')
  const [level, setLevel] = useState('download')
  const [linkName, setLinkName] = useState('')
  const [made, setMade] = useState('')
  const [error, setError] = useState('')
  const load = useCallback(() => void api<{ grants: Grant[]; links: Link[] }>(`/nodes/${node.id}/shares`).then(setData, (e) => setError(errorText(e))), [node.id])
  useEffect(() => {
    load()
    api<{ username: string }[]>('/users').then((u) => setPeople(u.map((x) => ({ kind: 'user', name: x.username }))), () => {})
    api<{ name: string }[]>('/groups').then((g) => setGroups(g.map((x) => ({ kind: 'group', name: x.name }))), () => {})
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

  const has = (w: Who) => !!data?.grants.some((g) => (w.kind === 'user' ? g.user : g.group) === w.name)
  const everyone = [...people, ...groups]
  const matches = everyone.filter((w) => !has(w) && w.name.toLowerCase().includes(typed.trim().toLowerCase())).slice(0, 6)
  const [searching, setSearching] = useState(false)
  // a number is a built-in role, anything else a custom one
  const rights = (value: string) => (ROLES[Number(value)] ? { perms: ROLES[Number(value)]!.perms } : { role: value })
  const give = (who: Who, value: string) => run(api(`/nodes/${node.id}/shares`, { [who.kind]: who.name, ...rights(value) }))
  const options: Option[] = [
    ...ROLES.map((r, i) => ({ value: String(i), label: r.name, about: ABOUT[i]! })),
    ...custom.map((r) => ({ value: r.id, label: r.name, about: `Can ${r.perms.map((p) => RIGHTS[p]).join(', ')}.` })),
  ]

  function add(e: FormEvent) {
    e.preventDefault()
    // Enter on a name not yet picked takes the first that fits
    const who = chosen ?? (typed.trim() ? matches[0] : undefined)
    if (!who) return setError('Pick a person or group from the list.')
    void give(who, role)
    setChosen(null)
    setTyped('')
  }
  function link(e: FormEvent) {
    e.preventDefault()
    run(
      api<{ token: string }>(`/nodes/${node.id}/links`, { access: level, name: linkName, password, days: days ? Number(days) : null }).then((r) => {
        setMade(`${location.origin}/#/link/${r.token}`)
        setPassword('')
        setLinkName('')
      }),
    )
  }
  const copy = () =>
    navigator.clipboard.writeText(made).then(
      () => tell('Link copied.'),
      () => tell("Couldn't copy. Select the link and copy it yourself.", { bad: true }),
    )

  const tabs = [
    { id: 'people' as const, label: 'People', count: data?.grants.length },
    { id: 'link' as const, label: 'Public link', count: data?.links.length },
  ]

  return (
    <Dialog title={`Share “${node.name}”`} onClose={onClose}>
      {links && (
        <div className="mb-4 flex gap-1 rounded-lg bg-lane p-1">
          {tabs.map((t) => (
            <button key={t.id} type="button" aria-pressed={tab === t.id} className={`flex-1 cursor-pointer rounded-md px-3 py-1.5 text-sm ${tab === t.id ? 'bg-paper font-semibold shadow' : 'text-muted hover:text-ink'}`} onClick={() => (setTab(t.id), setError(''))}>
              {t.label}
              {!!t.count && <span className="ml-1.5 text-muted">{t.count}</span>}
            </button>
          ))}
        </div>
      )}
      {node.view_only && <p className="mb-3 flex gap-2 rounded-md bg-paper-2 p-2 text-sm"><Eye size={16} className="mt-0.5 shrink-0" /> This is locked as view only, so nobody can change it until you unlock it.</p>}

      {tab === 'people' ? (
        <>
          <form onSubmit={add} className="flex flex-col gap-2">
            {chosen ? (
              <div className="field flex items-center gap-2">
                <Face who={chosen} />
                <span className="min-w-0 flex-1 truncate">{chosen.name}</span>
                <button type="button" className="btn-icon !size-7" aria-label="Choose someone else" onClick={() => setChosen(null)}>
                  <X size={15} />
                </button>
              </div>
            ) : (
              <div onFocus={() => setSearching(true)} onBlur={(e) => !e.currentTarget.contains(e.relatedTarget) && setSearching(false)}>
                <input className="field" aria-label="Person or group" placeholder="Add a person or group" autoComplete="off" value={typed} onChange={(e) => (setTyped(e.target.value), setError(''))} />
                {(searching || !!typed) && (
                  <ul className="mt-1 max-h-48 overflow-y-auto rounded-md border border-line">
                    {matches.map((w) => (
                      <li key={`${w.kind}:${w.name}`}>
                        <button type="button" className="flex w-full cursor-pointer items-center gap-2 px-2 py-1.5 text-left text-sm hover:bg-paper-2" onClick={() => (setChosen(w), setTyped(''), setSearching(false))}>
                          <Face who={w} />
                          <span className="min-w-0 flex-1 truncate">{w.name}</span>
                          {w.kind === 'group' && <span className="text-muted">Group</span>}
                        </button>
                      </li>
                    ))}
                    {!matches.length && <li className="px-3 py-2 text-sm text-muted">{typed ? 'Nobody by that name.' : 'There is nobody else to add.'}</li>}
                  </ul>
                )}
              </div>
            )}
            <div className="flex flex-wrap gap-2">
              <Choice label="Role" value={role} options={options} onChange={setRole} className="min-w-0 flex-1" />
              <button className="btn-primary">Share</button>
              <p className="w-full text-xs text-muted">{options.find((o) => o.value === role)?.about}</p>
            </div>
          </form>

          <h3 className="mt-4 mb-1 text-sm font-semibold">Who has access</h3>
          {data?.grants.length === 0 && <p className="py-2 text-sm text-muted">Not shared with anyone yet.</p>}
          <ul>
            {data?.grants.map((g) => {
              const who: Who = g.user ? { kind: 'user', name: g.user } : { kind: 'group', name: g.group! }
              const own = custom.find((r) => r.name === g.role)
              return (
                <li key={g.id} className="flex flex-wrap items-center gap-2 py-1.5 text-sm">
                  <Face who={who} />
                  <span className="min-w-0 flex-1 truncate">
                    {who.name}
                    {who.kind === 'group' && <span className="block text-xs text-muted">Group</span>}
                  </span>
                  <Choice label={`Role of ${who.name}`} value={own?.id ?? String(roleIndex(g.perms))} options={options} onChange={(v) => void give(who, v)} className="max-w-48" />
                  <button className="btn-icon" aria-label={`Remove ${who.name}`} title="Remove" onClick={() => run(api(`/grants/${g.id}`, undefined, 'DELETE'))}>
                    <X size={16} />
                  </button>
                </li>
              )
            })}
          </ul>
        </>
      ) : (
        <>
          <p className="mb-3 text-sm text-muted">Anyone with the link can use it, without an account.</p>
          <form className="flex flex-col gap-3" onSubmit={link}>
            <label className="text-sm">
              Name (only you and others who can share see it)
              <input className="field mt-1" maxLength={100} placeholder="For example, Family photos" value={linkName} onChange={(e) => setLinkName(e.target.value)} />
            </label>
            <div className="text-sm">
              Visitors can
              <div className="mt-1 flex flex-wrap gap-2">
                <Choice
                  label="Visitors can"
                  value={level}
                  options={levels(node as { name: string; is_dir?: boolean })}
                  onChange={(v) => {
                    setLevel(v)
                    // one that can change things shouldn't live for ever unless that is chosen
                    if ((v === 'edit' || v === 'collect') && !days) setDays('7')
                  }}
                  className="w-full"
                />
                <p className="w-full text-xs text-muted">{levels(node as { name: string; is_dir?: boolean }).find((o) => o.value === level)?.about}</p>
              </div>
            </div>
            <label className="text-sm">
              Password
              <input className="field mt-1" type="password" placeholder="None" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />
            </label>
            <label className="text-sm">
              Stops working
              <select className="field mt-1" value={days} onChange={(e) => setDays(e.target.value)}>
                <option value="">Never</option>
                <option value="1">After 1 day</option>
                <option value="7">After 7 days</option>
                <option value="30">After 30 days</option>
                <option value="90">After 90 days</option>
                <option value="365">After a year</option>
              </select>
            </label>
            <button className="btn-primary">
              <Link2 size={16} /> Create link
            </button>
          </form>
          {made && (
            <div className="mt-3 rounded-md bg-paper-2 p-2">
              <div className="flex gap-2">
                <input className="field min-w-0 flex-1" aria-label="New link" readOnly value={made} onFocus={(e) => e.target.select()} />
                <button type="button" className="btn" onClick={() => void copy()}>
                  <Copy size={16} /> Copy
                </button>
              </div>
              <p className="mt-1 text-xs text-muted">Copy it now. It can't be shown again.</p>
            </div>
          )}
          {!!data?.links.length && <h3 className="mt-4 mb-1 text-sm font-semibold">Links that work now</h3>}
          <ul>
            {data?.links.map((l) => (
              <li key={l.id} className="flex flex-wrap items-center gap-2 border-b border-line py-2 text-sm last:border-0">
                <span className="flex size-8 shrink-0 items-center justify-center rounded-full bg-lane">
                  <Link2 size={15} />
                </span>
                <span className="min-w-0 flex-1">
                  <span className="block truncate font-medium">{l.name || 'Unnamed link'}</span>
                  <span className="block text-xs text-muted">
                    {l.password ? 'Has a password' : 'No password'}, {l.expires ? `until ${when(l.expires)}` : 'no end date'}
                  </span>
                </span>
                <button className="btn-icon" aria-label={`Delete link ${l.name}`.trim()} title="Delete link" onClick={() => run(api(`/links/${l.id}`, undefined, 'DELETE'))}>
                  <Trash2 size={16} />
                </button>
                <Choice label={`Access of ${l.name || 'link'}`} value={l.access} options={levels(node as { name: string; is_dir?: boolean })} onChange={(v) => void run(api(`/links/${l.id}`, { access: v }, 'PATCH'))} className="w-full" />
                {(l.access === 'edit' || l.access === 'collect') && !l.expires && <p className="order-last w-full text-xs text-danger">Anyone with this link can change these files, with no end date.</p>}
              </li>
            ))}
          </ul>
        </>
      )}
      {error && <p role="alert" className="mt-2 text-sm text-danger">{error}</p>}
    </Dialog>
  )
}
