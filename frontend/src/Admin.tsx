import { useCallback, useEffect, useState, type FormEvent, type ReactNode } from 'react'
import { Fingerprint, FolderTree, Gauge, HardDrive, MonitorSmartphone, Server, History, KeyRound, LogOut, Mail, Trash2, Pencil, Plus, Search, ShieldCheck, ShieldOff, UserPlus, Users, UsersRound, Webhook } from 'lucide-react'
import { AuditLog } from './AuditLog'
import { api, errorText, fail, size, when, type Me } from './api'
import { Avatar, shownName } from './Avatar'
import { Field, GeneratedPassword, IconButton, Row, Rows, Switch, Toggle } from './elements'
import { EmailSettings } from './EmailSettings'
import { Browsers, History as SignIns, useReport } from './Logins'
import { StorageTab, SystemTab } from './Server'
import { Roles } from './Roles'
import { Sharing } from './Sharing'
import { SignInSettings } from './SignInSettings'
import { Tabs } from './Tabs'
import { ask, Card, confirmAsk, Dialog, tell, useAction } from './ui'
import { Webhooks } from './Webhooks'

const TABS = [
  { id: 'users', label: 'Users', icon: Users },
  { id: 'groups', label: 'Groups', icon: UsersRound },
  { id: 'folders', label: 'Team folders', icon: FolderTree },
  { id: 'signin', label: 'Sign-in', icon: KeyRound },
  { id: 'email', label: 'Email', icon: Mail },
  { id: 'roles', label: 'Roles', icon: ShieldCheck },
  { id: 'webhooks', label: 'Webhooks', icon: Webhook },
  { id: 'storage', label: 'Storage', icon: HardDrive },
  { id: 'system', label: 'System', icon: Server },
  { id: 'activity', label: 'Activity', icon: History },
]

export function Admin({ me, section }: { me: Me; section: string }) {
  const at = TABS.find((s) => s.id === section)?.id ?? 'users'
  return (
    <div className="min-h-0 flex-1 overflow-auto">
      <div className="mx-auto max-w-5xl p-2 sm:p-4">
        <h1 className="sr-only">Admin</h1>
        <Tabs tabs={TABS} at={at} base="admin" label="Admin" />
        <div className="mt-5 space-y-4">
        {at === 'users' && <UsersTab me={me} />}
        {at === 'groups' && <Groups />}
        {at === 'folders' && <Spaces />}
        {at === 'signin' && <SignInSettings />}
        {at === 'email' && <EmailSettings me={me} />}
        {at === 'roles' && <Roles />}
        {at === 'webhooks' && <Webhooks />}
        {at === 'storage' && <StorageTab />}
        {at === 'system' && <SystemTab />}
        {at === 'activity' && <AuditLog />}
        </div>
      </div>
    </div>
  )
}

type User = { username: string; display_name: string; color: string; avatar: string | null; email: string | null; email_verified: boolean; is_admin: boolean; disabled: boolean; totp: boolean; passkeys: number; created: number; seen: number | null }

const badge = 'ml-1.5 inline-flex items-center rounded bg-green-500/15 px-1.5 py-px align-middle text-[10px] font-medium text-[light-dark(#15803d,#4ade80)]'

function UsersTab({ me }: { me: Me }) {
  const [users, setUsers] = useState<User[] | null>(null)
  const [q, setQ] = useState('')
  const [status, setStatus] = useState('')
  const [creating, setCreating] = useState(false)
  const [editing, setEditing] = useState<User | null>(null)
  const [resetting, setResetting] = useState<User | null>(null)
  const [deleting, setDeleting] = useState<User | null>(null)
  const [looking, setLooking] = useState<User | null>(null)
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
  const emailLink = async (u: User) => {
    try {
      await api(`/admin/users/${encodeURIComponent(u.username)}/send-link`, {})
      tell(`Sent to ${u.email}.`)
    } catch (e) {
      tell(errorText(e), { bad: true })
    }
  }
  const setActive = async (u: User, on: boolean) => {
    if (on) return void change(u, { disabled: false }, 'Activated.')
    if (await confirmAsk(`Deactivate ${u.username}?`, { body: 'They are signed out and can’t sign in until you activate them again. Their files stay.', action: 'Deactivate', danger: true }))
      void change(u, { disabled: true }, 'Deactivated.')
  }
  const setAdmin = async (u: User, on: boolean) => {
    if (await confirmAsk(on ? `Make ${u.username} an admin?` : `Remove admin from ${u.username}?`, { body: on ? 'Admins manage users, sign-in and server settings.' : 'They keep their account and files.', action: on ? 'Make admin' : 'Remove admin' }))
      void change(u, { is_admin: on }, 'Saved.')
  }
  const resetTwoFactor = async (u: User) => {
    if (await confirmAsk(`Turn off two-factor sign-in for ${u.username}?`, { action: 'Turn off', danger: true })) void change(u, { reset_2fa: true }, 'Two-factor sign-in is off.')
  }

  const find = q.trim().toLowerCase().replace(/^@/, '')
  const shown = (users ?? []).filter(
    (u) => (!find || `${u.display_name} ${u.username} ${u.email ?? ''}`.toLowerCase().includes(find)) && (!status || (status === 'off') === u.disabled),
  )
  return (
    <>
      <div className="flex flex-wrap items-center gap-3">
        <div className="relative w-full max-w-xs">
          <Search size={15} className="pointer-events-none absolute top-2.5 left-2.5 text-muted" aria-hidden />
          <input className="field !pl-8" type="search" placeholder="Search name, username or email" aria-label="Search users" value={q} onChange={(e) => setQ(e.target.value)} />
        </div>
        <select className="field !w-auto" aria-label="Status" value={status} onChange={(e) => setStatus(e.target.value)}>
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
      <div className="sheet relative overflow-x-auto">
        <table className="w-full text-sm">
          <thead>
            <tr className="border-b border-line text-left text-xs text-muted">
              <th className="p-3 font-medium">Display name</th>
              <th className="p-3 font-medium">Admin</th>
              <th className="p-3 font-medium">Active</th>
              <th className="p-3 font-medium whitespace-nowrap">Last active</th>
              <th className="p-3 font-medium">Created</th>
              <th className="p-3">
                <span className="sr-only">Actions</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {shown.map((u) => {
              // your own account is changed under Profile
              const mine = u.username === me.username
              return (
                <tr key={u.username} className="border-b border-line last:border-0">
                  <td className="p-3">
                    <div className="flex items-center gap-2">
                      <Avatar person={u} size={28} />
                      <div className="min-w-0">
                        <div className="font-medium whitespace-nowrap">
                          {shownName(u)}
                          {mine && <span className="ml-1 text-xs text-muted">(you)</span>}
                          {u.passkeys > 0 && (
                            <span title="Passkeys" className={`${badge} gap-0.5`}>
                              <Fingerprint size={10} aria-hidden /> {u.passkeys}
                            </span>
                          )}
                          {u.totp && (
                            <span title="Two-factor sign-in is on" className={`${badge} gap-0.5`}>
                              <ShieldCheck size={10} aria-hidden /> 2FA
                            </span>
                          )}
                        </div>
                        <div className="max-w-64 truncate text-xs text-muted">
                          @{u.username}
                          {u.email && ` · ${u.email}`}
                          {u.email && !u.email_verified && ' (not confirmed)'}
                        </div>
                      </div>
                    </div>
                  </td>
                  <td className="p-3">
                    <Toggle label={`${u.username} is an admin`} checked={u.is_admin} disabled={mine} onChange={(on) => void setAdmin(u, on)} />
                  </td>
                  <td className="p-3">
                    <Toggle label={`${u.username} is active`} checked={!u.disabled} disabled={mine} onChange={(on) => void setActive(u, on)} />
                  </td>
                  <td className="p-3 text-xs whitespace-nowrap text-muted">{u.seen ? when(u.seen) : '—'}</td>
                  <td className="p-3 text-xs whitespace-nowrap text-muted">{when(u.created)}</td>
                  <td className="p-3">
                    {!mine && (
                      <div className="flex justify-end gap-0.5">
                        <IconButton icon={Pencil} label={`Edit ${u.username}`} onClick={() => setEditing(u)} />
                        <IconButton icon={MonitorSmartphone} label={`Devices and sign-ins of ${u.username}`} onClick={() => setLooking(u)} />
                        <IconButton icon={KeyRound} label={`Set a password for ${u.username}`} onClick={() => setResetting(u)} />
                        {!!u.email && u.email_verified && !u.disabled && <IconButton icon={Mail} label={`Email ${u.username} a password link`} onClick={() => void emailLink(u)} />}
                        {u.totp && <IconButton icon={ShieldOff} label={`Reset two-factor for ${u.username}`} onClick={() => void resetTwoFactor(u)} />}
                        <IconButton icon={Trash2} danger label={`Delete ${u.username}`} onClick={() => setDeleting(u)} />
                      </div>
                    )}
                  </td>
                </tr>
              )
            })}
          </tbody>
        </table>
        {users && shown.length === 0 && <p className="p-6 text-center text-sm text-muted">No one matches that search.</p>}
      </div>
      {creating && <NewUser onClose={() => setCreating(false)} done={load} />}
      {editing && <EditUser user={editing} onClose={() => setEditing(null)} done={load} />}
      {looking && <Devices user={looking} onClose={() => setLooking(null)} signOut={() => change(looking, { sign_out: true }, 'Signed out everywhere.')} />}
      {resetting && <SetPassword user={resetting} onClose={() => setResetting(null)} done={load} />}
      {deleting && <DeleteUser user={deleting} others={(users ?? []).filter((u) => u.username !== deleting.username && !u.disabled)} me={me.username} onClose={() => setDeleting(null)} done={load} />}
    </>
  )
}

/** The two buttons at the foot of a dialog. */
function Foot({ onClose, children }: { onClose: () => void; children: ReactNode }) {
  return (
    <div className="flex justify-end gap-2 pt-1">
      <button type="button" className="btn" onClick={onClose}>
        Cancel
      </button>
      {children}
    </div>
  )
}

function TheirPassword({ value, onChange, must, setMust }: { value: string; onChange: (v: string) => void; must: boolean; setMust: (v: boolean) => void }) {
  return (
    <>
      <div className="space-y-1">
        <span className="block text-xs font-medium text-muted">Password</span>
        <GeneratedPassword value={value} onChange={onChange} />
      </div>
      <Switch checked={must} onChange={setMust}>
        They must choose their own at the next sign-in
      </Switch>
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
        <Field label="Username">
          <input className="field" data-autofocus autoCapitalize="none" autoComplete="off" value={username} onChange={(e) => setUsername(e.target.value)} required />
        </Field>
        <Field label="Display name">
          <input className="field" maxLength={64} autoComplete="off" value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
        <Field label="Email" hint="For signing in with their address or with Google.">
          <input className="field" type="email" autoComplete="off" value={email} onChange={(e) => setEmail(e.target.value)} required={link} />
        </Field>
        <Switch checked={link} onChange={setLink}>
          Email them a link to choose their password
        </Switch>
        {!link && <TheirPassword value={password} onChange={setPassword} must={must} setMust={setMust} />}
        {message && <p className="text-sm text-danger">{message}</p>}
        <Foot onClose={onClose}>
          <button className="btn-primary">Create account</button>
        </Foot>
      </form>
    </Dialog>
  )
}

function Devices({ user, onClose, signOut }: { user: User; onClose: () => void; signOut: () => Promise<void> }) {
  const base = `/admin/users/${encodeURIComponent(user.username)}`
  const [report, load] = useReport(`${base}/logins`)
  const drop = (what: string) => api(`${base}/${what}`, undefined, 'DELETE').then(load)
  return (
    <Dialog title={`Devices of ${user.username}`} onClose={onClose} wide>
      {report && (
        <div className="space-y-4">
          <p className="text-sm text-muted">Signing out everywhere also stops the passwords made for devices.</p>
          <Browsers report={report} end={(id) => drop(`sessions/${id}`)} />
          <Card title="WebDAV passwords">
            <Rows empty="None.">
              {report.passwords.map((p) => (
                <Row key={p.id} title={p.name} sub={p.used ? `last used ${when(p.used)}` : 'never used'}>
                  <button type="button" className="btn btn-sm" aria-label={`Remove ${p.name}`} onClick={() => void drop(`app-passwords/${p.id}`).catch(fail)}>
                    Remove
                  </button>
                </Row>
              ))}
            </Rows>
          </Card>
          <SignIns log={report.log} />
          <button
            type="button"
            className="btn-danger"
            onClick={async () => {
              if (await confirmAsk(`Sign ${user.username} out everywhere?`, { body: 'Browsers are signed out, and passwords made for devices stop working.', action: 'Sign out', danger: true })) await signOut().then(load)
            }}
          >
            <LogOut size={14} aria-hidden /> Sign out everywhere
          </button>
        </div>
      )}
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
        <Foot onClose={onClose}>
          <button className="btn-primary">Set password</button>
        </Foot>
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
        <Field label="Give their files to">
          <select className="field" value={heir} onChange={(e) => setHeir(e.target.value)}>
            {others.map((u) => (
              <option key={u.username} value={u.username}>
                {shownName(u)}
                {u.username === me ? ' (you)' : ''}
              </option>
            ))}
          </select>
        </Field>
        <Field label={`Type ${user.username} to confirm`}>
          <input className="field" autoComplete="off" autoCapitalize="none" value={typed} onChange={(e) => setTyped(e.target.value)} />
        </Field>
        {message && <p className="text-sm text-danger">{message}</p>}
        <Foot onClose={onClose}>
          <button className="btn-danger" disabled={busy || typed !== user.username}>
            Delete user
          </button>
        </Foot>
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
        <Field label="Display name">
          <input className="field" data-autofocus maxLength={64} value={name} placeholder={user.username} onChange={(e) => setName(e.target.value)} />
        </Field>
        <Field label="Email" hint="Saving confirms the address is theirs: they can sign in with it.">
          <input className="field" type="email" autoComplete="off" value={email} onChange={(e) => setEmail(e.target.value)} />
        </Field>
        <Switch checked={admin} onChange={setAdmin}>
          Admin: manages users, sign-in and team folders
        </Switch>
        {message && <p className="text-sm text-danger">{message}</p>}
        <Foot onClose={onClose}>
          <button className="btn-primary">Save</button>
        </Foot>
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
    <div className="max-w-3xl space-y-4">
      <p className="text-sm text-muted">Share with a group to reach everyone in it at once. Saving a group under an existing name replaces its members.</p>
      <form className="sheet space-y-3 p-4" onSubmit={submit}>
        <Field label="Group name">
          <input className="field" value={name} onChange={(e) => setName(e.target.value)} required />
        </Field>
        <Field label="Members" hint="Usernames, separated by spaces.">
          <input className="field" autoCapitalize="none" value={members} onChange={(e) => setMembers(e.target.value)} />
        </Field>
        <button className="btn-primary">
          <Plus size={15} aria-hidden /> Save group
        </button>
      </form>
      {message && <p className="text-sm">{message}</p>}
      {groups.length === 0 && <p className="rounded-xl border border-dashed border-line p-6 text-center text-sm text-muted">No groups yet.</p>}
      <Rows>
        {groups.map((g) => (
          <Row key={g.name} title={g.name} sub={g.members.join(', ') || 'No members'}>
            <IconButton
              icon={Pencil}
              label={`Edit ${g.name}`}
              onClick={() => {
                setName(g.name)
                setMembers(g.members.join(', '))
              }}
            />
            <IconButton icon={Trash2} danger label={`Delete ${g.name}`} onClick={async () => (await confirmAsk(`Delete the group ${g.name}?`, { action: 'Delete', danger: true })) && run(async () => (await api(`/groups/${encodeURIComponent(g.name)}`, undefined, 'DELETE'), load(), 'Deleted.'))} />
          </Row>
        ))}
      </Rows>
    </div>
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
    <Row key={top} title={label} sub={limit(top) === undefined ? 'No limit' : `Limit ${size(limit(top)!)}`}>
      {extra}
      <IconButton icon={Gauge} label={`Set a limit for ${label}`} onClick={() => setLimit(top, label)} />
    </Row>
  )
  return (
    <div className="max-w-3xl space-y-4">
      <p className="text-sm text-muted">Folders a team owns together. A limit counts files, earlier versions and trash.</p>
      <form
        className="flex gap-2"
        onSubmit={(e) => {
          e.preventDefault()
          run(async () => (await api('/admin/teams', { name }), setName(''), load(), 'Team folder created.'))
        }}
      >
        <input className="field max-w-xs" placeholder="New team folder" aria-label="New team folder" value={name} onChange={(e) => setName(e.target.value)} required />
        <button className="btn-primary">
          <Plus size={15} aria-hidden /> Create
        </button>
      </form>
      {message && <p className="text-sm">{message}</p>}
      <h2 className="font-semibold">Team folders</h2>
      <Rows empty="No team folders yet.">{data.teams.map((t) => row(`Shared/${t.name}`, `Team: ${t.name}`, <IconButton icon={Users} label={`Members of ${t.name}`} onClick={() => setSharing(t)} />))}</Rows>
      <h2 className="font-semibold">Limits for people</h2>
      <Rows>{users.map((u) => row(u, u))}</Rows>
      {sharing && <Sharing node={sharing} links={false} onClose={() => setSharing(null)} />}
    </div>
  )
}
