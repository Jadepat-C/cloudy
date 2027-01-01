import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react'
import { Bell, Camera, Download, KeyRound, MonitorSmartphone, Trash2, UserRound } from 'lucide-react'
import { api, applyTheme, errorText, fail, when, type Me, type Theme } from './api'
import { Avatar, COLORS, shownName } from './Avatar'
import { Field, PasswordInput, Row, Rows, Switch } from './elements'
import { GoogleImport } from './GoogleImport'
import { Browsers, History, useReport } from './Logins'
import { Connections, Passkeys } from './SignInSettings'
import { Tabs } from './Tabs'
import { Card, confirmAsk, tell, useAction } from './ui'

const TABS = [
  { id: 'account', label: 'Account', icon: UserRound },
  { id: 'security', label: 'Security', icon: KeyRound },
  { id: 'notifications', label: 'Notifications', icon: Bell },
  { id: 'devices', label: 'Devices', icon: MonitorSmartphone },
  { id: 'import', label: 'Import', icon: Download },
]

export function Profile({ me, refresh, section, notice }: { me: Me; refresh: () => void; section: string; notice: string }) {
  const at = TABS.find((s) => s.id === section)?.id ?? 'account'
  return (
    <div className="min-h-0 flex-1 overflow-auto">
      <div className="mx-auto max-w-2xl p-2 sm:p-4">
        <h1 className="mb-3 text-xl font-semibold">Profile</h1>
        <Tabs tabs={TABS} at={at} base="profile" label="Profile" compact />
        <div className="mt-5 space-y-6">
        {notice && (
          <p className="sheet p-4 text-sm" role="status">
            {notice}
          </p>
        )}
        {at === 'account' && (
          <>
            <AccountTab me={me} refresh={refresh} />
            <EmailAddress me={me} refresh={refresh} />
          </>
        )}
        {at === 'security' && (
          <>
            {me.password_login && <Password me={me} refresh={refresh} />}
            {me.passkey_login && <Passkeys hasPassword={me.has_password} />}
            {(me.totp || me.totp_allowed) && me.password_login && <TwoFactor me={me} refresh={refresh} />}
            <Connections />
          </>
        )}
        {at === 'notifications' && <EmailNotices me={me} refresh={refresh} />}
        {at === 'devices' && (
          <>
            <SignedIn />
            <Devices me={me} />
          </>
        )}
        {at === 'import' && <GoogleImport admin={me.is_admin} />}
        </div>
      </div>
    </div>
  )
}

/** The middle of the picture as a small square JPEG, which also leaves behind where and with what it was taken. */
async function square(file: File) {
  const image = await createImageBitmap(file)
  const side = Math.min(image.width, image.height)
  const canvas = document.createElement('canvas')
  canvas.width = canvas.height = 256
  const draw = canvas.getContext('2d')!
  draw.fillStyle = '#fff'
  draw.fillRect(0, 0, 256, 256)
  draw.imageSmoothingQuality = 'high'
  draw.drawImage(image, (image.width - side) / 2, (image.height - side) / 2, side, side, 0, 0, 256, 256)
  return new Promise<Blob>((done, no) => canvas.toBlob((b) => (b ? done(b) : no(new Error('no picture'))), 'image/jpeg', 0.85))
}

function AccountTab({ me, refresh }: { me: Me; refresh: () => void }) {
  const [name, setName] = useState(me.display_name)
  const [color, setColor] = useState(me.color)
  const [over, setOver] = useState(false)
  const input = useRef<HTMLInputElement>(null)
  const { message, run } = useAction()

  const upload = async (file?: File) => {
    if (!file) return
    try {
      const picture = await square(file)
      const res = await fetch('/api/me/avatar', { method: 'PUT', body: picture })
      if (!res.ok) throw new Error()
      refresh()
      tell('Picture saved.')
    } catch {
      tell('That picture could not be used. Try a JPEG or PNG.', { bad: true })
    }
  }
  const remove = async () => {
    try {
      await api('/me/avatar', undefined, 'DELETE')
      refresh()
    } catch (e) {
      tell(errorText(e), { bad: true })
    }
  }
  const save = (e: FormEvent) => {
    e.preventDefault()
    run(async () => {
      await api('/me/profile', { display_name: name, color })
      refresh()
      return 'Saved.'
    })
  }
  const theme = async (theme: Theme) => {
    applyTheme(theme)
    try {
      await api('/me/profile', { theme })
      refresh()
    } catch (e) {
      tell(errorText(e), { bad: true })
    }
  }
  const person = { username: me.username, display_name: name, color, avatar: me.avatar }
  return (
    <form className="sheet space-y-4 p-5" onSubmit={save}>
      <div className="flex items-center gap-4">
        <button
          type="button"
          aria-label="Change picture"
          title="Change picture"
          className={`group relative shrink-0 cursor-pointer rounded-full ${over ? 'ring-2 ring-accent ring-offset-2' : ''}`}
          onClick={() => input.current?.click()}
          onDragOver={(e) => (e.preventDefault(), setOver(true))}
          onDragLeave={() => setOver(false)}
          onDrop={(e) => {
            e.preventDefault()
            e.stopPropagation()
            setOver(false)
            void upload(e.dataTransfer.files[0])
          }}
        >
          <Avatar person={person} size={72} />
          <span className="absolute inset-0 flex items-center justify-center rounded-full bg-black/45 text-white opacity-0 group-hover:opacity-100">
            <Camera size={22} aria-hidden />
          </span>
        </button>
        <div className="min-w-0 space-y-1.5">
          <div className="truncate font-medium">
            {shownName(person)} {name && <span className="font-normal text-muted">@{me.username}</span>}
          </div>
          <div className="flex flex-wrap gap-2">
            <button type="button" className="btn btn-sm" onClick={() => input.current?.click()}>
              <Camera size={14} aria-hidden /> {me.avatar ? 'Change picture' : 'Upload picture'}
            </button>
            {me.avatar && (
              <button type="button" className="btn btn-sm !border-transparent !bg-transparent hover:!bg-hover" onClick={remove}>
                <Trash2 size={14} aria-hidden /> Remove
              </button>
            )}
          </div>
          <p className="text-xs text-muted">Click or drop an image. It is cut to a square.</p>
        </div>
        <input
          ref={input}
          type="file"
          accept="image/png,image/jpeg,image/webp,image/gif"
          hidden
          onChange={(e) => {
            void upload(e.target.files?.[0])
            e.target.value = ''
          }}
        />
      </div>
      <Field label="Display name">
        <input className="field" value={name} maxLength={64} placeholder={me.username} onChange={(e) => setName(e.target.value)} />
      </Field>
      <fieldset className="space-y-1">
        <legend className="mb-1 text-xs font-medium text-muted">Colour</legend>
        <div className="flex flex-wrap gap-1.5">
          {COLORS.map((c) => (
            <button
              key={c}
              type="button"
              aria-label={`Colour ${c}`}
              aria-pressed={color === c}
              className={`size-6 cursor-pointer rounded-full ${color === c ? 'ring-2 ring-accent ring-offset-1 ring-offset-paper' : ''}`}
              style={{ background: c }}
              onClick={() => setColor(c)}
            />
          ))}
        </div>
      </fieldset>
      <Field label="Theme">
        <select className="field" value={me.theme} onChange={(e) => void theme(e.target.value as Theme)}>
          <option value="system">Same as this device</option>
          <option value="light">Light</option>
          <option value="dark">Dark</option>
        </select>
      </Field>
      <button className="btn-primary">Save</button>
      {message && <p className="text-sm">{message}</p>}
    </form>
  )
}

function Password({ me, refresh }: { me: Me; refresh: () => void }) {
  const [current, setCurrent] = useState('')
  const [next, setNext] = useState('')
  const [again, setAgain] = useState('')
  const { message, run } = useAction()
  const differ = again.length > 0 && next !== again
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (next !== again) return
    run(async () => {
      await api('/me/password', { current, new: next })
      setCurrent('')
      setNext('')
      setAgain('')
      refresh()
      return 'Password changed. Other devices were signed out.'
    })
  }
  return (
    <form className="sheet space-y-4 p-5" onSubmit={submit}>
      <h2 className="font-semibold">{me.has_password ? 'Change password' : 'Set a password'}</h2>
      {me.has_password && (
        <Field label="Current password">
          <PasswordInput autoComplete="current-password" value={current} onChange={(e) => setCurrent(e.target.value)} required />
        </Field>
      )}
      <Field label="New password" hint="At least 8 characters.">
        <PasswordInput autoComplete="new-password" minLength={8} value={next} onChange={(e) => setNext(e.target.value)} required />
      </Field>
      <Field label="Confirm new password">
        <PasswordInput autoComplete="new-password" minLength={8} value={again} onChange={(e) => setAgain(e.target.value)} required />
      </Field>
      {differ && <p className="text-sm text-danger">The two passwords differ.</p>}
      <button className="btn-primary" disabled={next.length < 8 || next !== again}>
        Save
      </button>
      {message && <p className="text-sm">{message}</p>}
    </form>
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
      <p className="text-sm text-muted">A code from an authenticator app is asked for after your password.</p>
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
          {(!me.totp || me.has_password) &&
            (me.totp ? (
              <Field label="Your password">
                <PasswordInput autoComplete="current-password" value={value} onChange={(e) => setValue(e.target.value)} required />
              </Field>
            ) : (
              <Field label="6-digit code">
                <input className="field font-mono" inputMode="numeric" autoComplete="one-time-code" value={value} onChange={(e) => setValue(e.target.value)} required />
              </Field>
            ))}
          <button className={me.totp ? 'btn' : 'btn-primary'}>{me.totp ? 'Turn off' : 'Turn on'}</button>
        </form>
      )}
      {message && <p className="text-sm">{message}</p>}
    </Card>
  )
}

type AppPassword = { id: string; name: string; created: number; used: number | null }

/** The address one signs in with and gets mail at. An admin may keep the changing of it to themselves. */
function EmailAddress({ me, refresh }: { me: Me; refresh: () => void }) {
  const [email, setEmail] = useState(me.email ?? '')
  const { message, run } = useAction()
  const submit = (e: FormEvent) => {
    e.preventDefault()
    run(async () => {
      const r = await api<{ confirm_sent: boolean }>('/me/email', { email, notify: me.notify_email })
      refresh()
      return r.confirm_sent ? 'Saved. Open the link we emailed you to confirm the address.' : 'Saved.'
    })
  }
  return (
    <Card title="Email">
      <form className="space-y-4" onSubmit={submit}>
        <Field label="Email address" hint={me.own_email ? 'Sign in with it instead of your username, and get notifications there.' : 'Set by an admin. Ask one to change it.'}>
          <input className="field" type="email" value={email} readOnly={!me.own_email} disabled={!me.own_email} onChange={(e) => setEmail(e.target.value)} />
        </Field>
        {me.own_email && <button className="btn-primary">Save email</button>}
      </form>
      {me.email && !me.email_verified && (
        <p className="text-sm text-muted">
          This address isn’t confirmed, so you can’t sign in with it.{' '}
          {me.mail ? (
            <button type="button" className="cursor-pointer underline" onClick={() => run(async () => (await api('/me/email/confirm', {}), 'Sent. Open the link in the email.'))}>
              Send the confirmation link
            </button>
          ) : (
            'Sending email isn’t set up on this server, so ask an admin to save it for you.'
          )}
        </p>
      )}
      {me.email && me.email_verified && <p className="text-sm text-muted">Confirmed: you can sign in with this address.</p>}
      {message && <p className="text-sm">{message}</p>}
    </Card>
  )
}

function EmailNotices({ me, refresh }: { me: Me; refresh: () => void }) {
  const [notify, setNotify] = useState(me.notify_email)
  const { message, run } = useAction()
  const change = (on: boolean) => {
    setNotify(on)
    run(async () => {
      await api('/me/email', { email: me.email ?? '', notify: on })
      refresh()
      return 'Saved.'
    })
  }
  return (
    <Card title="Email notifications">
      <Switch checked={notify} onChange={change}>
        Email me when something is shared with me or someone mentions me
      </Switch>
      {!me.email && (
        <p className="text-sm text-muted">
          You have no email address yet.{' '}
          <a className="underline" href="#/profile/account">
            Account
          </a>
        </p>
      )}
      {!me.mail && <p className="text-sm text-muted">Sending email isn't set up on this server yet.</p>}
      {message && <p className="text-sm">{message}</p>}
    </Card>
  )
}

function SignedIn() {
  const [report, load] = useReport('/me/logins')
  if (!report) return null
  return (
    <>
      <Browsers report={report} end={(id) => api(`/me/sessions/${id}`, undefined, 'DELETE').then(load)} endOthers={() => api('/me/sessions/end-others', {}).then(load)} />
      <History log={report.log} />
    </>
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
      <Rows empty="No app passwords yet.">
        {list.map((p) => (
          <Row key={p.id} title={p.name} sub={p.used ? `last used ${when(p.used)}` : 'never used'}>
            <button type="button" className="btn btn-sm" onClick={() => run(async () => (await api(`/me/app-passwords/${p.id}`, undefined, 'DELETE'), load(), ''))}>
              Revoke
            </button>
          </Row>
        ))}
      </Rows>
      <form className="flex gap-2" onSubmit={submit}>
        <input className="field min-w-0 flex-1" placeholder="Device name" aria-label="Device name" value={name} onChange={(e) => setName(e.target.value)} required />
        <button className="btn">New app password</button>
      </form>
      {made && (
        <p className="rounded-md bg-paper-2 p-2 text-sm break-all">
          Copy it now, it isn't shown again: <code>{made}</code>
        </p>
      )}
      {list.length > 0 && (
        <button
          type="button"
          className="btn-danger"
          onClick={async () => {
            if (await confirmAsk('Remove all WebDAV passwords?', { body: 'Every drive and sync tool using them is cut off at once.', action: 'Remove all', danger: true }))
              run(async () => (await api('/me/app-passwords', undefined, 'DELETE'), setMade(''), load(), 'Removed.'))
          }}
        >
          <Trash2 size={14} aria-hidden /> Remove all
        </button>
      )}
      {message && <p className="text-sm">{message}</p>}
    </Card>
  )
}
