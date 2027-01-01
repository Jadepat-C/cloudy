import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { api, fail, when } from './api'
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
      <ul className="text-sm">
        {data.identities.map((i) => (
          <li key={i.id} className="flex items-center gap-2 border-b border-line py-1.5">
            <span className="min-w-0 flex-1 truncate">
              {i.label ?? 'A removed provider'} <span className="text-muted">{i.email}</span>
            </span>
            <button className="btn" onClick={() => run(async () => (await api(`/me/sso/${i.id}`, undefined, 'DELETE'), load(), 'Disconnected.'))}>
              Disconnect
            </button>
          </li>
        ))}
      </ul>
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
type Settings = { password: boolean; passkeys: boolean; totp: boolean; invites: boolean; open_signup: boolean; providers: Provider[]; redirect_uri: string }

const SWITCHES = [
  ['password', 'Sign in with a password'],
  ['passkeys', 'Sign in with a passkey'],
  ['totp', 'Let people add two-factor sign-in'],
  ['invites', 'Invite links'],
  ['open_signup', 'Anyone who can reach the site may create an account'],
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
  const text = (key: 'label' | 'issuer' | 'client_id' | 'client_secret' | 'allowed_domains', placeholder: string, required = false, type = 'text') => (
    <input className="field" type={type} placeholder={placeholder} aria-label={placeholder} autoCapitalize="none" autoComplete="off" required={required} value={form![key]} onChange={(e) => setForm({ ...form!, [key]: e.target.value })} />
  )
  return (
    <Card title="Signing in">
      {SWITCHES.map(([key, label]) => (
        <label key={key} className="flex items-center gap-2 text-sm">
          <input type="checkbox" checked={settings[key]} onChange={(e) => run(async () => (await api('/admin/signin', { [key]: e.target.checked }), load(), ''))} />
          {label}
        </label>
      ))}
      <h3 className="pt-2 font-medium">Single sign-on providers (OpenID Connect)</h3>
      <p className="text-sm text-muted">Someone whose confirmed email address matches is signed in to their account. Accounts with two-factor codes connect the provider from Profile → Security instead.</p>
      <p className="text-sm break-words text-muted">
        Redirect address to enter at the provider: <code>{settings.redirect_uri}</code>
      </p>
      <ul className="text-sm">
        {settings.providers.map((p) => (
          <li key={p.id} className="flex items-center gap-2 border-b border-line py-1.5">
            <span className="min-w-0 flex-1 truncate">
              {p.label || 'SSO'} <span className="text-muted">{p.issuer}{p.enabled ? '' : ' (off)'}</span>
            </span>
            <button className="btn" onClick={() => setForm({ ...p, client_secret: '', allowed_domains: p.allowed_domains.join(' ') })}>
              Edit
            </button>
            <button className="btn" onClick={async () => (await confirmAsk('Remove this provider?', { body: 'People who sign in with it will need another way.', action: 'Remove', danger: true })) && run(async () => (await api(`/admin/sso/${p.id}`, undefined, 'DELETE'), load(), 'Removed.'))}>
              Remove
            </button>
          </li>
        ))}
      </ul>
      {form ? (
        <form className="space-y-3" onSubmit={save}>
          {text('label', 'Button name, e.g. Google')}
          {text('issuer', 'Issuer address, https://…', true)}
          {text('client_id', 'Client ID', true)}
          {text('client_secret', form.id ? 'Client secret (empty keeps the current one)' : 'Client secret', !form.id, 'password')}
          {text('allowed_domains', 'Only these email domains may join (optional)')}
          <label className="flex items-center gap-2 text-sm">
            <input type="checkbox" checked={form.enabled} onChange={(e) => setForm({ ...form, enabled: e.target.checked })} /> Switched on
          </label>
          <label className="flex items-center gap-2 text-sm">
            <input type="checkbox" checked={form.trust_email} onChange={(e) => setForm({ ...form, trust_email: e.target.checked })} /> Trust its email addresses (a provider you run)
          </label>
          <div className="flex gap-2">
            <button className="btn-primary">Save provider</button>
            <button type="button" className="btn" onClick={() => setForm(null)}>
              Cancel
            </button>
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
      {message && <p className="text-sm">{message}</p>}
    </Card>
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
      <ul className="text-sm">
        {list.map((p) => (
          <li key={p.id} className="flex items-center gap-2 border-b border-line py-1.5">
            <span className="min-w-0 flex-1 truncate">
              {p.name} <span className="text-muted">{p.used ? `last used ${when(p.used)}` : 'never used'}</span>
            </span>
            <button className="btn" onClick={() => run(async () => (await api(`/me/passkeys/${p.id}`, undefined, 'DELETE'), load(), 'Removed.'))}>
              Remove
            </button>
          </li>
        ))}
      </ul>
      {passkeysWork() ? (
        <form className="space-y-3" onSubmit={add}>
          <input className="field" placeholder="Name, e.g. my iPhone" value={name} onChange={(e) => setName(e.target.value)} />
          {hasPassword && <input className="field" type="password" placeholder="Your password" aria-label="Password for adding a passkey" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} required />}
          <button className="btn">Add a passkey</button>
        </form>
      ) : (
        <p className="text-sm text-muted">This browser or address can't use passkeys (they need HTTPS).</p>
      )}
      {message && <p className="text-sm">{message}</p>}
    </Card>
  )
}
