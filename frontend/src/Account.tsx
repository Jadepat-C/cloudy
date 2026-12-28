import { useCallback, useEffect, useState, type FormEvent, type ReactNode } from 'react'
import { AuditLog } from './AuditLog'
import { api, errorText, fail, size, when, type Me } from './api'
import { GoogleImport } from './GoogleImport'
import { Roles } from './Roles'
import { Webhooks } from './Webhooks'
import { Sharing } from './Sharing'
import { Connections, Passkeys, SignInSettings } from './SignInSettings'
import { ask, Card, confirmAsk, tell, useAction } from './ui'

const SECTIONS = [
  { id: 'security', label: 'Sign-in and security', admin: false },
  { id: 'apps', label: 'Devices and import', admin: false },
  { id: 'people', label: 'People', admin: true },
  { id: 'server', label: 'Server', admin: true },
  { id: 'log', label: 'Activity log', admin: true },
]

export function Account({ me, refresh, section, notice }: { me: Me; refresh: () => void; section: string; notice: string }) {
  const tabs = SECTIONS.filter((s) => me.is_admin || !s.admin)
  const at = tabs.find((s) => s.id === section)?.id ?? 'security'
  return (
    <div className="min-h-0 flex-1 overflow-auto">
      <div className="mx-auto max-w-2xl space-y-3 pb-4">
        <h1 className="px-1 pt-1 text-xl font-semibold">Account and settings</h1>
        {tabs.length > 1 && (
          <nav className="flex gap-1 overflow-x-auto border-b border-line" aria-label="Settings">
            {tabs.map((s) => (
              <a key={s.id} href={`#/account/${s.id}`} aria-current={at === s.id ? 'page' : undefined} className={`border-b-2 px-3 py-2 text-sm whitespace-nowrap ${at === s.id ? 'border-accent font-semibold' : 'border-transparent text-muted hover:text-ink'}`}>
                {s.label}
              </a>
            ))}
          </nav>
        )}
        {notice && (
          <p className="sheet p-4 text-sm" role="status">
            {notice}
          </p>
        )}
        {at === 'security' && (
          <>
            {me.password_login && <Password me={me} refresh={refresh} />}
            {(me.totp || me.totp_allowed) && me.password_login && <TwoFactor me={me} refresh={refresh} />}
            {me.passkey_login && <Passkeys hasPassword={me.has_password} />}
            <Connections />
            <Email me={me} refresh={refresh} />
          </>
        )}
        {at === 'apps' && (
          <>
            <Devices me={me} />
            <GoogleImport admin={me.is_admin} />
          </>
        )}
        {at === 'people' && (
          <>
            <Users me={me} />
            <Groups />
            <Spaces />
          </>
        )}
        {at === 'log' && <AuditLog />}
        {at === 'server' && (
          <>
            <SignInSettings />
            <Roles />
            <Webhooks />
          </>
        )}
      </div>
    </div>
  )
}

function Password({ me, refresh }: { me: Me; refresh: () => void }) {
  const [current, setCurrent] = useState('')
  const [next, setNext] = useState('')
  const { message, run } = useAction()
  const submit = (e: FormEvent) => {
    e.preventDefault()
    run(async () => {
      await api('/me/password', { current, new: next })
      setCurrent('')
      setNext('')
      refresh()
      return 'Password changed. Other devices were signed out.'
    })
  }
  return (
    <Card title="Password">
      <form className="space-y-3" onSubmit={submit}>
        {me.has_password && <input className="field" type="password" placeholder="Current password" autoComplete="current-password" value={current} onChange={(e) => setCurrent(e.target.value)} required />}
        <input className="field" type="password" placeholder="New password" autoComplete="new-password" value={next} onChange={(e) => setNext(e.target.value)} required />
        <button className="btn">{me.has_password ? 'Change password' : 'Set a password'}</button>
      </form>
      {message && <p className="text-sm">{message}</p>}
    </Card>
  )
}

function TwoFactor({ me, refresh }: { me: Me; refresh: () => void }) {
  const [setup, setSetup] = useState<{ secret: string; url: string; qr: string } | null>(null)
  const [recovery, setRecovery] = useState<string[]>([])
  const [value, setValue] = useState('')
  const { message, run } = useAction()
  const submit = (e: FormEvent) => {
    e.preventDefault()
    run(async () => {
      if (me.totp) await api('/me/2fa/disable', { password: value })
      else setRecovery((await api<{ recovery: string[] }>('/me/2fa/enable', { code: value })).recovery)
      setValue('')
      setSetup(null)
      refresh()
      return me.totp ? 'Two-factor sign-in is off.' : 'Two-factor sign-in is on.'
    })
  }
  return (
    <Card title={`Two-factor sign-in: ${me.totp ? 'on' : 'off'}`}>
      {!me.totp && !setup && (
        <button className="btn" onClick={() => run(async () => (setSetup(await api('/me/2fa/setup', {})), ''))}>
          Set up
        </button>
      )}
      {!me.totp && setup && (
        <>
          <p className="text-sm">Scan this with your authenticator app, then enter the code it shows.</p>
          <img className="rounded bg-white p-2" width={200} height={200} alt="QR code" src={`data:image/svg+xml;utf8,${encodeURIComponent(setup.qr)}`} />
          <p className="text-sm break-all">
            Or add this key: <code>{setup.secret}</code> (<a className="underline" href={setup.url}>open the app</a>)
          </p>
        </>
      )}
      {recovery.length > 0 && (
        <div className="rounded-md bg-paper-2 p-3 text-sm">
          <p className="mb-1">Recovery codes, each works once if you lose your phone. Save them now, they aren't shown again:</p>
          <pre>{recovery.join('\n')}</pre>
        </div>
      )}
      {(me.totp || setup) && (
        <form className="space-y-3" onSubmit={submit}>
          {(!me.totp || me.has_password) && <input className="field" type={me.totp ? 'password' : 'text'} placeholder={me.totp ? 'Your password' : '6-digit code'} value={value} onChange={(e) => setValue(e.target.value)} required />}
          <button className="btn">{me.totp ? 'Turn off' : 'Turn on'}</button>
        </form>
      )}
      {message && <p className="text-sm">{message}</p>}
    </Card>
  )
}

type AppPassword = { id: string; name: string; created: number; used: number | null }

function Email({ me, refresh }: { me: Me; refresh: () => void }) {
  const [email, setEmail] = useState(me.email ?? '')
  const [notify, setNotify] = useState(me.notify_email)
  const { message, run } = useAction()
  const submit = (e: FormEvent) => {
    e.preventDefault()
    run(async () => {
      await api('/me/email', { email, notify })
      refresh()
      return 'Saved.'
    })
  }
  return (
    <Card title="Email notifications">
      <form className="flex flex-col gap-2" onSubmit={submit}>
        <input className="field" type="email" placeholder="Email address" aria-label="Email address" value={email} onChange={(e) => setEmail(e.target.value)} />
        <label className="flex items-center gap-2 text-sm">
          <input type="checkbox" checked={notify} onChange={(e) => setNotify(e.target.checked)} /> Email me when something is shared with me or someone mentions me
        </label>
        <button className="btn self-start">Save email</button>
      </form>
      {!me.mail && <p className="text-sm text-muted">Sending email isn't set up on this server yet.</p>}
      {message && <p className="text-sm">{message}</p>}
    </Card>
  )
}

function Devices({ me }: { me: Me }) {
  const [list, setList] = useState<AppPassword[]>([])
  const [name, setName] = useState('')
  const [made, setMade] = useState('')
  const { message, run } = useAction()
  const load = useCallback(() => void api<AppPassword[]>('/me/app-passwords').then(setList, fail), [])
  useEffect(load, [load])
  const submit = (e: FormEvent) => {
    e.preventDefault()
    run(async () => {
      setMade((await api<{ password: string }>('/me/app-passwords', { name })).password)
      setName('')
      load()
      return ''
    })
  }
  return (
    <Card title="Connect as a drive (WebDAV)">
      <p className="text-sm break-words">
        Address: <code>{location.origin}/dav/</code> · username: <code>{me.username}</code>. Use an app password from here, one per device, not your account password.
      </p>
      <ul className="text-sm">
        {list.map((p) => (
          <li key={p.id} className="flex items-center gap-2 border-b border-line py-1.5">
            <span className="min-w-0 flex-1 truncate">
              {p.name} <span className="text-muted">{p.used ? `last used ${when(p.used)}` : 'never used'}</span>
            </span>
            <button className="btn" onClick={() => run(async () => (await api(`/me/app-passwords/${p.id}`, undefined, 'DELETE'), load(), ''))}>
              Revoke
            </button>
          </li>
        ))}
      </ul>
      <form className="flex gap-2" onSubmit={submit}>
        <input className="field" placeholder="Device name" value={name} onChange={(e) => setName(e.target.value)} required />
        <button className="btn whitespace-nowrap">New app password</button>
      </form>
      {made && (
        <p className="rounded-md bg-paper-2 p-2 text-sm break-all">
          Copy it now, it isn't shown again: <code>{made}</code>
        </p>
      )}
      {message && <p className="text-sm">{message}</p>}
    </Card>
  )
}

type User = { username: string; is_admin: boolean; disabled: boolean; totp: boolean }

function Users({ me }: { me: Me }) {
  const [users, setUsers] = useState<User[]>([])
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [invite, setInvite] = useState('')
  const { message, run } = useAction()
  const load = useCallback(() => void api<User[]>('/users').then(setUsers, fail), [])
  useEffect(load, [load])
  const submit = (e: FormEvent) => {
    e.preventDefault()
    run(async () => {
      await api('/admin/users', { username, password })
      setUsername('')
      setPassword('')
      load()
      return 'Account created.'
    })
  }
  const change = (name: string, body: object, done: string) =>
    run(async () => {
      await api(`/admin/users/${encodeURIComponent(name)}`, body)
      load()
      return done
    })
  return (
    <Card title="People">
      <ul className="text-sm">
        {users.map((u) => (
          <li key={u.username} className="flex flex-wrap items-center gap-2 border-b border-line py-1.5">
            <span className="min-w-0 flex-1">
              {u.username} <span className="text-muted">{[u.is_admin && 'admin', u.disabled && 'deactivated', u.totp && '2FA'].filter(Boolean).join(', ')}</span>
            </span>
            {u.username !== me.username && (
              <>
                <button
                  className="btn"
                  onClick={async () => {
                    const p = await ask(`New password for ${u.username}`, { label: 'New password', action: 'Set password', secret: true, body: 'Their passkeys and single sign-on connections are removed too.' })
                    if (p) change(u.username, { password: p }, 'Password set.')
                  }}
                >
                  Password
                </button>
                {u.totp && (
                  <button className="btn" onClick={async () => (await confirmAsk(`Turn off two-factor sign-in for ${u.username}?`, { action: 'Turn off', danger: true })) && change(u.username, { reset_2fa: true }, '2FA is off.')}>
                    Reset 2FA
                  </button>
                )}
                <button className="btn" onClick={() => change(u.username, { disabled: !u.disabled }, u.disabled ? 'Activated.' : 'Deactivated.')}>
                  {u.disabled ? 'Activate' : 'Deactivate'}
                </button>
              </>
            )}
          </li>
        ))}
      </ul>
      <form className="space-y-3" onSubmit={submit}>
        <input className="field" placeholder="Username" autoCapitalize="none" autoComplete="off" value={username} onChange={(e) => setUsername(e.target.value)} required />
        <input className="field" type="password" placeholder="Password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} required />
        <button className="btn">Add account</button>
      </form>
      <button className="btn" onClick={() => run(async () => (setInvite(`${location.origin}/#/invite/${(await api<{ token: string }>('/admin/invites', {})).token}`), ''))}>
        Make an invite link
      </button>
      {invite && <p className="text-sm break-all">Works once, for 7 days: {invite}</p>}
      {message && <p className="text-sm">{message}</p>}
    </Card>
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
    api<User[]>('/users').then((u) => setUsers(u.map((x) => x.username)), fail)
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
