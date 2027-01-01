import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { api, fail, when } from './api'
import { Pencil, Trash2 } from 'lucide-react'
import { Field, IconButton, PasswordInput, Row, Rows, Switch, Toggle } from './elements'
import { addPasskey, passkeysWork } from './passkeys'
import { Card, confirmAsk, useAction } from './ui'

type Connection = { id: string; email: string | null; provider: string; label: string | null }

/** One's own connections to sign-in providers. Nothing to show when there are none. */
export function Connections() {
  const [data, setData] = useState<{ providers: { id: string; label: string }[]; identities: Connection[] }>({ providers: [], identities: [] })
  const { message, run } = useAction()
  const load = useCallback(() => void api<typeof data>('/me/sso').then(setData, fail), [])
  useEffect(load, [load])
  if (!data.providers.length && !data.identities.length) return null
  return (
    <Card title="Single sign-on">
      <Rows>
        {data.identities.map((i) => (
          <Row key={i.id} title={i.label ?? 'A removed provider'} sub={i.email}>
            <button className="btn btn-sm" onClick={() => run(async () => (await api(`/me/sso/${i.id}`, undefined, 'DELETE'), load(), 'Disconnected.'))}>
              Disconnect
            </button>
          </Row>
        ))}
      </Rows>
      <div className="flex flex-wrap gap-2">
        {data.providers.map((p) => (
          <button key={p.id} className="btn" onClick={() => run(async () => (location.assign((await api<{ url: string }>('/me/sso', { provider: p.id })).url), ''))}>
            Connect {p.label}
          </button>
        ))}
      </div>
      {message && <p className="text-sm">{message}</p>}
    </Card>
  )
}

type Provider = { id: string; enabled: boolean; issuer: string; client_id: string; label: string; allowed_domains: string[]; trust_email: boolean; has_secret: boolean }
type Settings = { password: boolean; passkeys: boolean; totp: boolean; invites: boolean; open_signup: boolean; own_email: boolean; providers: Provider[]; redirect_uri: string }

const SWITCHES = [
  ['password', 'Sign in with a password', 'A username or email and a password.'],
  ['passkeys', 'Sign in with a passkey', 'Fingerprint, face or device PIN, without typing a password.'],
  ['totp', 'Let people add two-factor sign-in', 'A code from an authenticator app after the password.'],
  ['own_email', 'Let people set their own email address', 'They can sign in with it once they open the confirmation link sent there. Off: only an admin sets addresses, under Users.'],
  ['invites', 'Invite links', 'A link you make lets one person create their account.'],
  ['open_signup', 'Anyone who can reach the site may create an account', 'Leave this off unless the site is only reachable by people you trust.'],
] as const

const empty = { id: '', enabled: true, issuer: '', client_id: '', client_secret: '', label: '', allowed_domains: '', trust_email: false }

/** For administrators: which ways of signing in are on. */
export function SignInSettings() {
  const [settings, setSettings] = useState<Settings | null>(null)
  const [form, setForm] = useState<typeof empty | null>(null)
  const { message, run } = useAction()
  const load = useCallback(() => void api<Settings>('/admin/signin').then(setSettings, fail), [])
  useEffect(load, [load])
  if (!settings) return null

  const save = (e: FormEvent) => {
    e.preventDefault()
    if (!form) return
    run(async () => {
      const body = { ...form, allowed_domains: form.allowed_domains.split(/[\s,]+/).filter(Boolean) }
      await api(form.id ? `/admin/sso/${form.id}` : '/admin/sso', body)
      setForm(null)
      load()
     
      return 'Saved.'
    })
  }
  const text = (key: 'label' | 'issuer' | 'client_id' | 'client_secret' | 'allowed_domains', label: string, placeholder = '', required = false) => (
    <Field label={label}>
      {key === 'client_secret' ? (
        <PasswordInput autoComplete="off" placeholder={placeholder} required={required} value={form![key]} onChange={(e) => setForm({ ...form!, [key]: e.target.value })} />
      ) : (
        <input className="field" placeholder={placeholder} autoCapitalize="none" autoComplete="off" required={required} value={form![key]} onChange={(e) => setForm({ ...form!, [key]: e.target.value })} />
      )}
    </Field>
  )
  return (
    <div className="max-w-2xl space-y-4">
      {SWITCHES.map(([key, label, hint]) => (
        <section key={key} className="sheet flex items-start justify-between gap-4 p-4">
          <div>
            <h2 className="font-semibold">{label}</h2>
            <p className="mt-1 text-sm text-muted">{hint}</p>
          </div>
          <Toggle label={label} checked={settings[key]} onChange={(on) => run(async () => (await api('/admin/signin', { [key]: on }), load(), ''))} />
        </section>
      ))}
      <section className="sheet space-y-3 p-4">
        <h2 className="font-semibold">Single sign-on providers (OpenID Connect)</h2>
        <p className="text-sm text-muted">Someone whose confirmed email address matches is signed in to their account. Accounts with two-factor codes connect the provider from Profile → Security instead.</p>
        <p className="text-sm break-words text-muted">
          Redirect address to enter at the provider: <code>{settings.redirect_uri}</code>
        </p>
        <Rows>
          {settings.providers.map((p) => (
            <Row key={p.id} title={<>{p.label || 'SSO'}{!p.enabled && <span className="ml-1.5 text-xs font-normal text-muted">(off)</span>}</>} sub={p.issuer}>
              <IconButton icon={Pencil} label={`Edit ${p.label || 'SSO'}`} onClick={() => setForm({ ...p, client_secret: '', allowed_domains: p.allowed_domains.join(' ') })} />
              <IconButton
                icon={Trash2}
                danger
                label={`Remove ${p.label || 'SSO'}`}
                onClick={async () => (await confirmAsk('Remove this provider?', { body: 'People who sign in with it will need another way.', action: 'Remove', danger: true })) && run(async () => (await api(`/admin/sso/${p.id}`, undefined, 'DELETE'), load(), 'Removed.'))}
              />
            </Row>
          ))}
        </Rows>
        {form ? (
          <form className="space-y-3" onSubmit={save}>
            {text('label', 'Button name', 'e.g. Google')}
            {text('issuer', 'Issuer address', 'https://…', true)}
            {text('client_id', 'Client ID', '', true)}
            {text('client_secret', 'Client secret', form.id ? 'Empty keeps the current one' : '', !form.id)}
            {text('allowed_domains', 'Only these email domains may join (optional)')}
            <Switch checked={form.enabled} onChange={(enabled) => setForm({ ...form, enabled })}>
              Switched on
            </Switch>
            <Switch checked={form.trust_email} onChange={(trust_email) => setForm({ ...form, trust_email })}>
              Trust its email addresses (a provider you run)
            </Switch>
            <div className="flex justify-end gap-2">
              <button type="button" className="btn" onClick={() => setForm(null)}>
                Cancel
              </button>
              <button className="btn-primary">Save provider</button>
            </div>
          </form>
        ) : (
          <div className="flex flex-wrap gap-2">
            {!settings.providers.some((p) => p.issuer.includes('accounts.google.com')) && (
              <button className="btn" onClick={() => setForm({ ...empty, label: 'Google', issuer: 'https://accounts.google.com', enabled: true })}>
                Add Google
              </button>
            )}
            <button className="btn" onClick={() => setForm(empty)}>
              Add a provider
            </button>
          </div>
        )}
      </section>
      {message && <p className="text-sm">{message}</p>}
    </div>
  )
}

type Passkey = { id: string; name: string; created: number; used: number | null }

export function Passkeys({ hasPassword }: { hasPassword: boolean }) {
  const [list, setList] = useState<Passkey[]>([])
  const [name, setName] = useState('')
  const [password, setPassword] = useState('')
  const { message, run } = useAction()
  const load = useCallback(() => void api<Passkey[]>('/me/passkeys').then(setList, fail), [])
  useEffect(load, [load])
  const add = (e: FormEvent) => {
    e.preventDefault()
    run(async () => {
      await addPasskey(name, password)
      setName('')
      setPassword('')
      load()
      return 'Passkey added.'
    })
  }
  return (
    <Card title="Passkeys">
      <p className="text-sm text-muted">Sign in with your fingerprint, face or device PIN, without typing a password.</p>
      <Rows>
        {list.map((p) => (
          <Row key={p.id} title={p.name} sub={p.used ? `last used ${when(p.used)}` : 'never used'}>
            <button className="btn btn-sm" onClick={() => run(async () => (await api(`/me/passkeys/${p.id}`, undefined, 'DELETE'), load(), 'Removed.'))}>
              Remove
            </button>
          </Row>
        ))}
      </Rows>
      {passkeysWork() ? (
        <form className="space-y-3" onSubmit={add}>
          <Field label="Name">
            <input className="field" placeholder="e.g. my iPhone" value={name} onChange={(e) => setName(e.target.value)} />
          </Field>
          {hasPassword && (
            <Field label="Your password">
              <PasswordInput aria-label="Password for adding a passkey" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} required />
            </Field>
          )}
          <button className="btn">Add a passkey</button>
        </form>
      ) : (
        <p className="text-sm text-muted">This browser or address can't use passkeys (they need HTTPS).</p>
      )}
      {message && <p className="text-sm">{message}</p>}
    </Card>
  )
}
