import { useCallback, useEffect, useState, type FormEvent, type ReactNode } from 'react'
import { Copy, Dices, FolderTree, History, KeyRound, LogOut, Mail, Trash2, Pencil, Plus, Search, ShieldCheck, ShieldOff, UserCheck, UserPlus, UserRound, UserX, Users, UsersRound, Webhook } from 'lucide-react'
import { AuditLog } from './AuditLog'
import { api, errorText, fail, size, when, type Me } from './api'
import { Avatar, shownName } from './Avatar'
import { EmailSettings } from './EmailSettings'
import { Roles } from './Roles'
import { Sharing } from './Sharing'
import { SignInSettings } from './SignInSettings'
import { Tabs } from './Tabs'
import { ask, Card, confirmAsk, Dialog, Menu, tell, useAction } from './ui'
import { Webhooks } from './Webhooks'

const TABS = [
  { id: 'users', label: 'Users', icon: Users },
  { id: 'groups', label: 'Groups', icon: UsersRound },
  { id: 'folders', label: 'Team folders', icon: FolderTree },
  { id: 'signin', label: 'Sign-in', icon: KeyRound },
  { id: 'email', label: 'Email', icon: Mail },
  { id: 'roles', label: 'Roles', icon: ShieldCheck },
  { id: 'webhooks', label: 'Webhooks', icon: Webhook },
  { id: 'activity', label: 'Activity', icon: History },
]

export function Admin({ me, section }: { me: Me; section: string }) {
  const at = TABS.find((s) => s.id === section)?.id ?? 'users'
  return (
    <div className="min-h-0 flex-1 overflow-auto">
      <div className="mx-auto max-w-5xl space-y-4 pb-4">
        <h1 className="px-1 pt-1 text-xl font-semibold">Admin</h1>
        <Tabs tabs={TABS} at={at} base="admin" label="Admin" />
        {at === 'users' && <UsersTab me={me} />}
        {at === 'groups' && <Groups />}
        {at === 'folders' && <Spaces />}
        {at === 'signin' && <SignInSettings />}
        {at === 'email' && <EmailSettings me={me} />}
        {at === 'roles' && <Roles />}
        {at === 'webhooks' && <Webhooks />}
        {at === 'activity' && <AuditLog />}
      </div>
    </div>
  )
}

type User = { username: string; display_name: string; color: string; avatar: string | null; email: string | null; email_verified: boolean; is_admin: boolean; disabled: boolean; totp: boolean; passkeys: number; created: number }

const badge = 'ml-1.5 inline-flex items-center rounded px-1.5 py-px align-middle text-[10px] font-medium'

function UsersTab({ me }: { me: Me }) {
  const [users, setUsers] = useState<User[] | null>(null)
  const [q, setQ] = useState('')
  const [status, setStatus] = useState('')
  const [creating, setCreating] = useState(false)
  const [editing, setEditing] = useState<User | null>(null)
  const [resetting, setResetting] = useState<User | null>(null)
  const [deleting, setDeleting] = useState<User | null>(null)
  const [invite, setInvite] = useState('')
  const load = useCallback(() => void api<User[]>('/users').then(setUsers, fail), [])
  useEffect(load, [load])

  const change = async (u: User, body: object, done: string) => {
    try {
      await api(`/admin/users/${encodeURIComponent(u.username)}`, body)
      load()
      tell(done)
    } catch (e) {
      tell(errorText(e), { bad: true })
    }
  }
  const actions = (u: User) => [
    { label: 'Edit', icon: Pencil, onSelect: () => setEditing(u) },
    { label: 'Set password', icon: KeyRound, onSelect: () => setResetting(u) },
    !!u.email && u.email_verified && !u.disabled && {
      label: 'Email a password link',
      icon: Mail,
      onSelect: async () => {
        try {
          await api(`/admin/users/${encodeURIComponent(u.username)}/send-link`, {})
          tell(`Sent to ${u.email}.`)
        } catch (e) {
          tell(errorText(e), { bad: true })
        }
      },
    },
    {
      label: 'Sign out everywhere',
      icon: LogOut,
      onSelect: async () => (await confirmAsk(`Sign ${u.username} out everywhere?`, { body: 'Browsers are signed out, and passwords made for devices stop working.', action: 'Sign out' })) && void change(u, { sign_out: true }, 'Signed out everywhere.'),
    },
    !!u.totp && {
      label: 'Reset two-factor',
      icon: ShieldOff,
      onSelect: async () => (await confirmAsk(`Turn off two-factor sign-in for ${u.username}?`, { action: 'Turn off', danger: true })) && void change(u, { reset_2fa: true }, 'Two-factor sign-in is off.'),
    },
    u.disabled
      ? { label: 'Activate', icon: UserCheck, onSelect: () => void change(u, { disabled: false }, 'Activated.') }
      : {
          label: 'Deactivate',
          icon: UserX,
          danger: true,
          onSelect: async () => (await confirmAsk(`Deactivate ${u.username}?`, { body: 'They are signed out and can’t sign in until you activate them again. Their files stay.', action: 'Deactivate', danger: true })) && void change(u, { disabled: true }, 'Deactivated.'),
        },
    { label: 'Delete user', icon: Trash2, danger: true, onSelect: () => setDeleting(u) },
  ]

  const find = q.trim().toLowerCase().replace(/^@/, '')
  const shown = (users ?? []).filter(
    (u) => (!find || `${u.display_name} ${u.username} ${u.email ?? ''}`.toLowerCase().includes(find)) && (!status || (status === 'off') === u.disabled),
  )
  return (
    <>
      <div className="flex flex-wrap items-center gap-2">
        <div className="relative w-full max-w-xs">
          <Search size={15} className="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-muted" aria-hidden />
          <input className="field !py-1.5 !pl-9 !text-sm" type="search" placeholder="Search name, username or email" aria-label="Search users" value={q} onChange={(e) => setQ(e.target.value)} />
        </div>
        <select className="field !w-auto !py-1.5 !text-sm" aria-label="Status" value={status} onChange={(e) => setStatus(e.target.value)}>
          <option value="">Everyone</option>
          <option value="on">Active</option>
          <option value="off">Deactivated</option>
        </select>
        <span className="text-sm text-muted">
          {shown.length} {shown.length === 1 ? 'user' : 'users'}
        </span>
        <div className="ml-auto flex gap-2">
          <button
            className="btn"
            onClick={async () => {
              try {
                setInvite(`${location.origin}/#/invite/${(await api<{ token: string }>('/admin/invites', {})).token}`)
              } catch (e) {
                tell(errorText(e), { bad: true })
              }
            }}
          >
            <UserPlus size={16} aria-hidden /> Invite link
          </button>
          <button className="btn-primary" onClick={() => setCreating(true)}>
            <Plus size={16} aria-hidden /> New user
          </button>
        </div>
      </div>
      {invite && (
        <p className="sheet p-3 text-sm break-all">
          Works once, for 7 days: <code>{invite}</code>
        </p>
      )}
      <div className="sheet overflow-x-auto">
        <table className="w-full text-sm">
          <thead>
            <tr className="border-b border-line text-left text-xs text-muted">
              <th className="p-3 font-medium">User</th>
              <th className="p-3 font-medium">Role</th>
              <th className="p-3 font-medium">Status</th>
              <th className="hidden p-3 font-medium sm:table-cell">Created</th>
              <th className="p-3">
                <span className="sr-only">Actions</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {shown.map((u) => (
              <tr key={u.username} className={`border-b border-line last:border-0 ${u.disabled ? 'text-muted' : ''}`}>
                <td className="p-3">
                  <div className="flex items-center gap-2">
                    <Avatar person={u} size={32} />
                    <div className="min-w-0">
                      <div className="font-medium">
                        {shownName(u)}
                        {u.username === me.username && <span className="ml-1 text-xs text-muted">(you)</span>}
                        {u.totp && <span className={`${badge} bg-green-500/15 text-[light-dark(#15803d,#4ade80)]`}>2FA</span>}
                        {u.passkeys > 0 && <span className={`${badge} bg-green-500/15 text-[light-dark(#15803d,#4ade80)]`}>Passkey</span>}
                      </div>
                      <div className="truncate text-xs text-muted">
                        @{u.username}
                        {u.email && ` · ${u.email}`}
                        {u.email && !u.email_verified && ' (not confirmed)'}
                      </div>
                    </div>
                  </div>
                </td>
                <td className="p-3">{u.is_admin ? 'Admin' : 'User'}</td>
                <td className="p-3">{u.disabled ? 'Deactivated' : 'Active'}</td>
                <td className="hidden p-3 text-xs text-muted sm:table-cell">{when(u.created)}</td>
                <td className="p-3 text-right">
                  {/* your own account is changed under Profile */}
                  {u.username !== me.username && <Menu label={`Actions for ${u.username}`} items={actions(u)} />}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
        {users && shown.length === 0 && (
          <p className="flex items-center justify-center gap-2 p-6 text-sm text-muted">
            <UserRound size={16} aria-hidden /> No one matches that search.
          </p>
        )}
      </div>
      {creating && <NewUser onClose={() => setCreating(false)} done={load} />}
      {editing && <EditUser user={editing} onClose={() => setEditing(null)} done={load} />}
      {resetting && <SetPassword user={resetting} onClose={() => setResetting(null)} done={load} />}
      {deleting && <DeleteUser user={deleting} others={(users ?? []).filter((u) => u.username !== deleting.username && !u.disabled)} me={me.username} onClose={() => setDeleting(null)} done={load} />}
    </>
  )
}

// no look-alikes: it may be read out or copied by hand
const generate = () => [...crypto.getRandomValues(new Uint32Array(16))].map((n) => 'abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789'[n % 55]).join('')

/** A password an admin types for someone: visible, with a way to make a good one. */
function TheirPassword({ value, onChange, must, setMust }: { value: string; onChange: (v: string) => void; must: boolean; setMust: (v: boolean) => void }) {
  return (
    <>
      <div className="space-y-1 text-sm">
        <span className="font-medium">Password</span>
        <div className="flex gap-2">
          <input className="field min-w-0 flex-1" aria-label="Password" autoComplete="off" spellCheck={false} autoCapitalize="none" minLength={8} value={value} onChange={(e) => onChange(e.target.value)} required />
          <button type="button" className="btn shrink-0" onClick={() => onChange(generate())}>
            <Dices size={15} aria-hidden /> Generate
          </button>
          <button type="button" className="btn-icon shrink-0" aria-label="Copy password" title="Copy" disabled={!value} onClick={() => navigator.clipboard?.writeText(value).then(() => tell('Copied.'))}>
            <Copy size={15} />
          </button>
        </div>
      </div>
      <label className="flex items-center gap-2 text-sm">
        <input type="checkbox" checked={must} onChange={(e) => setMust(e.target.checked)} /> They must choose their own at the next sign-in
      </label>
    </>
  )
}

function NewUser({ onClose, done }: { onClose: () => void; done: () => void }) {
  const [username, setUsername] = useState('')
  const [name, setName] = useState('')
  const [email, setEmail] = useState('')
  const [password, setPassword] = useState('')
  const [link, setLink] = useState(false)
  const [must, setMust] = useState(true)
  const { message, run } = useAction()
  const submit = (e: FormEvent) => {
    e.preventDefault()
    run(async () => {
      await api('/admin/users', { username, display_name: name, email, send_link: link, password: link ? '' : password, must_change: must })
      done()
      tell(link ? `Account created and a link sent to ${email}.` : 'Account created.')
      onClose()
      return ''
    })
  }
  return (
    <Dialog title="New user" onClose={onClose}>
      <form className="space-y-3" onSubmit={submit}>
        <label className="block space-y-1 text-sm">
          <span className="font-medium">Username</span>
          <input className="field" data-autofocus autoCapitalize="none" autoComplete="off" value={username} onChange={(e) => setUsername(e.target.value)} required />
        </label>
        <label className="block space-y-1 text-sm">
          <span className="font-medium">Display name</span>
          <input className="field" maxLength={64} autoComplete="off" value={name} onChange={(e) => setName(e.target.value)} />
        </label>
        <label className="block space-y-1 text-sm">
          <span className="font-medium">Email</span>
          <input className="field" type="email" autoComplete="off" value={email} onChange={(e) => setEmail(e.target.value)} required={link} />
          <span className="block text-xs text-muted">For signing in with their address or with Google.</span>
        </label>
        <label className="flex items-center gap-2 text-sm">
          <input type="checkbox" checked={link} onChange={(e) => setLink(e.target.checked)} /> Email them a link to choose their password
        </label>
        {!link && <TheirPassword value={password} onChange={setPassword} must={must} setMust={setMust} />}
        {message && <p className="text-sm text-danger">{message}</p>}
        <button className="btn-primary">Create account</button>
      </form>
    </Dialog>
  )
}

function SetPassword({ user, onClose, done }: { user: User; onClose: () => void; done: () => void }) {
  const [password, setPassword] = useState('')
  const [must, setMust] = useState(true)
  const { message, run } = useAction()
  const submit = (e: FormEvent) => {
    e.preventDefault()
    run(async () => {
      await api(`/admin/users/${encodeURIComponent(user.username)}`, { password, must_change: must })
      done()
      tell('Password set.')
      onClose()
      return ''
    })
  }
  return (
    <Dialog title={`Set a password for ${user.username}`} onClose={onClose}>
      <form className="space-y-3" onSubmit={submit}>
        <p className="text-sm text-muted">They are signed out everywhere, and their passkeys and single sign-on connections are removed.</p>
        <TheirPassword value={password} onChange={setPassword} must={must} setMust={setMust} />
        {message && <p className="text-sm text-danger">{message}</p>}
        <button className="btn-primary">Set password</button>
      </form>
    </Dialog>
  )
}

function DeleteUser({ user, others, me, onClose, done }: { user: User; others: User[]; me: string; onClose: () => void; done: () => void }) {
  const [heir, setHeir] = useState(me)
  const [typed, setTyped] = useState('')
  const [busy, setBusy] = useState(false)
  const { message, run } = useAction()
  const submit = (e: FormEvent) => {
    e.preventDefault()
    setBusy(true)
    run(async () => {
      const r = await api<{ folder: string }>(`/admin/users/${encodeURIComponent(user.username)}/delete`, { give_to: heir })
      done()
      tell(`Deleted. Their files are in ${heir}’s “${r.folder}” folder.`)
      onClose()
      return ''
    }).finally(() => setBusy(false))
  }
  return (
    <Dialog title={`Delete ${user.username}?`} onClose={onClose}>
      <form className="space-y-3" onSubmit={submit}>
        <p className="text-sm text-muted">The account goes for good. No files are erased: everything they had, including their trash, moves into another person’s files. Their public links stop working. Their Private folder stays encrypted, so nobody else can open it.</p>
        <label className="block space-y-1 text-sm">
          <span className="font-medium">Give their files to</span>
          <select className="field" value={heir} onChange={(e) => setHeir(e.target.value)}>
            {others.map((u) => (
              <option key={u.username} value={u.username}>
                {shownName(u)}
                {u.username === me ? ' (you)' : ''}
              </option>
            ))}
          </select>
        </label>
        <label className="block space-y-1 text-sm">
          <span>
            Type <b>{user.username}</b> to confirm
          </span>
          <input className="field" autoComplete="off" autoCapitalize="none" value={typed} onChange={(e) => setTyped(e.target.value)} />
        </label>
        {message && <p className="text-sm text-danger">{message}</p>}
        <button className="btn-primary !bg-danger !text-[light-dark(white,black)]" disabled={busy || typed !== user.username}>
          Delete user
        </button>
      </form>
    </Dialog>
  )
}

function EditUser({ user, onClose, done }: { user: User; onClose: () => void; done: () => void }) {
  const [name, setName] = useState(user.display_name)
  const [admin, setAdmin] = useState(user.is_admin)
  const [email, setEmail] = useState(user.email ?? '')
  const { message, run } = useAction()
  const submit = (e: FormEvent) => {
    e.preventDefault()
    run(async () => {
      await api(`/admin/users/${encodeURIComponent(user.username)}`, { display_name: name, is_admin: admin, email })
      done()
      tell('Saved.')
      onClose()
      return ''
    })
  }
  return (
    <Dialog title={`Edit ${user.username}`} onClose={onClose}>
      <form className="space-y-3" onSubmit={submit}>
        <label className="block space-y-1 text-sm">
          <span className="font-medium">Display name</span>
          <input className="field" data-autofocus maxLength={64} value={name} placeholder={user.username} onChange={(e) => setName(e.target.value)} />
        </label>
        <label className="block space-y-1 text-sm">
          <span className="font-medium">Email</span>
          <input className="field" type="email" autoComplete="off" value={email} onChange={(e) => setEmail(e.target.value)} />
          <span className="block text-xs text-muted">Saving confirms the address is theirs: they can sign in with it.</span>
        </label>
        <label className="flex items-center gap-2 text-sm">
          <input type="checkbox" checked={admin} onChange={(e) => setAdmin(e.target.checked)} /> Admin: manages users, sign-in and team folders
        </label>
        {message && <p className="text-sm text-danger">{message}</p>}
        <button className="btn-primary">Save</button>
      </form>
    </Dialog>
  )
}

function Groups() {
  const [groups, setGroups] = useState<{ name: string; members: string[] }[]>([])
  const [name, setName] = useState('')
  const [members, setMembers] = useState('')
  const { message, run } = useAction()
  const load = useCallback(() => void api<typeof groups>('/groups').then(setGroups, fail), [])
  useEffect(load, [load])
  const submit = (e: FormEvent) => {
    e.preventDefault()
    run(async () => {
      await api('/groups', { name, members: members.split(/[\s,]+/).filter(Boolean) })
      setName('')
      setMembers('')
      load()
      return 'Saved.'
    })
  }
  return (
    <Card title="Groups">
      <ul className="text-sm">
        {groups.map((g) => (
          <li key={g.name} className="flex items-center gap-2 border-b border-line py-1.5">
            <span className="min-w-0 flex-1">
              {g.name} <span className="text-muted">{g.members.join(', ')}</span>
            </span>
            <button
              className="btn"
              onClick={() => {
                setName(g.name)
                setMembers(g.members.join(', '))
              }}
            >
              Edit
            </button>
            <button className="btn" onClick={async () => (await confirmAsk(`Delete the group ${g.name}?`, { action: 'Delete', danger: true })) && run(async () => (await api(`/groups/${encodeURIComponent(g.name)}`, undefined, 'DELETE'), load(), 'Deleted.'))}>
              Delete
            </button>
          </li>
        ))}
      </ul>
      <form className="space-y-3" onSubmit={submit}>
        <input className="field" placeholder="Group name" value={name} onChange={(e) => setName(e.target.value)} required />
        <input className="field" placeholder="Members (usernames, separated by spaces)" autoCapitalize="none" value={members} onChange={(e) => setMembers(e.target.value)} />
        <button className="btn">Save group</button>
      </form>
      {message && <p className="text-sm">{message}</p>}
    </Card>
  )
}

type Space = { teams: { id: string; name: string }[]; quotas: { top: string; bytes: number }[] }

function Spaces() {
  const [data, setData] = useState<Space>({ teams: [], quotas: [] })
  const [users, setUsers] = useState<string[]>([])
  const [name, setName] = useState('')
  const [sharing, setSharing] = useState<{ id: string; name: string } | null>(null)
  const { message, run } = useAction()
  const load = useCallback(() => void api<Space>('/admin/spaces').then(setData, fail), [])
  useEffect(() => {
    load()
    api<{ username: string }[]>('/users').then((u) => setUsers(u.map((x) => x.username)), fail)
  }, [load])
  const limit = (top: string) => data.quotas.find((q) => q.top === top)?.bytes
  const setLimit = async (top: string, label: string) => {
    const now = limit(top)
    const value = await ask(`Limit for ${label}`, { value: now === undefined ? '' : String(now / 1e9), label: 'Limit in GB', body: 'In GB. Leave empty for no limit.', action: 'Set limit' })
    if (value === null) return
    const gb = Number(value)
    if (value && !(gb >= 0)) return tell('Enter a number.', { bad: true })
    run(async () => (await api('/admin/quota', { top, bytes: value ? Math.round(gb * 1e9) : null }), load(), 'Saved.'))
  }
  const row = (top: string, label: string, extra?: ReactNode) => (
    <li key={top} className="flex items-center gap-2 border-b border-line py-1.5">
      <span className="min-w-0 flex-1 truncate">
        {label} <span className="text-muted">{limit(top) === undefined ? '' : `limit ${size(limit(top)!)}`}</span>
      </span>
      {extra}
      <button className="btn" onClick={() => setLimit(top, label)}>
        Limit
      </button>
    </li>
  )
  return (
    <Card title="Team folders and limits">
      <ul className="text-sm">
        {data.teams.map((t) =>
          row(
            `Shared/${t.name}`,
            `Team: ${t.name}`,
            <button className="btn" onClick={() => setSharing(t)}>
              Members
            </button>,
          ),
        )}
        {users.map((u) => row(u, u))}
      </ul>
      <form
        className="flex gap-2"
        onSubmit={(e) => {
          e.preventDefault()
          run(async () => (await api('/admin/teams', { name }), setName(''), load(), 'Team folder created.'))
        }}
      >
        <input className="field" placeholder="New team folder" value={name} onChange={(e) => setName(e.target.value)} required />
        <button className="btn">Create</button>
      </form>
      <p className="text-sm text-muted">A limit counts files, earlier versions and trash.</p>
      {message && <p className="text-sm">{message}</p>}
      {sharing && <Sharing node={sharing} links={false} onClose={() => setSharing(null)} />}
    </Card>
  )
}
