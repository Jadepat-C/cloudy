import { useState, type FormEvent } from 'react'
import { api, ApiError, errorText, type SignInOptions } from './api'
import { passkeySignIn, passkeysWork } from './passkeys'

/** Sign in, create the first admin, or create an account (open sign-up or an invite). */
export function SignIn({ setup, options, invite, failed, onDone }: { setup: boolean; options: SignInOptions; invite: string; failed: string; onDone: () => void }) {
  const [form, setForm] = useState({ username: '', password: '', code: '' })
  const [creating, setCreating] = useState(!!invite)
  const [needCode, setNeedCode] = useState(false)
  const [error, setError] = useState(failed)
  const [busy, setBusy] = useState(false)
  const set = (k: keyof typeof form) => (e: { target: { value: string } }) => setForm({ ...form, [k]: e.target.value })
  const register = setup || creating
  // the first administrator always starts with a password
  const password = setup || options.password

  async function submit(e: FormEvent) {
    e.preventDefault()
    setBusy(true)
    setError('')
    try {
      if (setup) await api('/setup', form)
      else if (creating) await api('/signup', { ...form, invite })
      else await api('/login', form)
      if (invite) location.hash = ''
      onDone()
    } catch (err) {
      if (err instanceof ApiError && err.code === 'totp_required') setNeedCode(true)
      else if (creating && err instanceof ApiError && err.code === 'forbidden') setError('This invite is used up or too old.')
      else setError(errorText(err))
    } finally {
      setBusy(false)
    }
  }

  return (
    <main className="grid min-h-dvh place-items-center p-4">
      <form onSubmit={submit} className="w-full max-w-sm space-y-3 rounded-xl border border-line bg-paper p-6 shadow-lg">
        <h1 className="mb-2 flex items-center justify-center gap-2.5 text-2xl font-semibold">
          <img src="/icon.svg" alt="" className="size-9 rounded-lg" /> Cloudy
        </h1>
        {setup && <p className="text-sm text-muted">Create the first administrator. The setup code is in the server log.</p>}
        {password && (
          <>
            {setup && <input className="field" placeholder="Setup code" value={form.code} onChange={set('code')} required />}
            <input className="field" placeholder="Username" autoComplete="username" autoCapitalize="none" value={form.username} onChange={set('username')} required />
            <input className="field" type="password" placeholder="Password" autoComplete={register ? 'new-password' : 'current-password'} value={form.password} onChange={set('password')} required />
            {needCode && <input className="field" placeholder="6-digit or recovery code" autoComplete="one-time-code" autoFocus value={form.code} onChange={set('code')} required />}
          </>
        )}
        {error && <p className="text-sm text-danger">{error}</p>}
        {password && (
          <button className="btn-primary w-full py-2" disabled={busy}>
            {register ? 'Create account' : 'Sign in'}
          </button>
        )}
        {!setup && !invite && options.passkeys && passkeysWork() && (
          <button
            type="button"
            className="btn w-full py-2"
            onClick={() =>
              passkeySignIn().then(onDone, (e) => setError(e instanceof ApiError ? errorText(e) : 'No passkey was used.'))
            }
          >
            Sign in with a passkey
          </button>
        )}
        {!setup &&
          options.providers.map((p) => (
            <a key={p.id} className="btn block w-full py-2 text-center" href={`/api/auth/sso/start?provider=${encodeURIComponent(p.id)}${invite ? `&invite=${encodeURIComponent(invite)}` : ''}`}>
              {invite ? 'Join' : 'Sign in'} with {p.label}
            </a>
          ))}
        {password && options.signup && !setup && !invite && (
          <button type="button" className="w-full cursor-pointer text-sm underline" onClick={() => setCreating(!creating)}>
            {creating ? 'I already have an account' : 'Create an account'}
          </button>
        )}
      </form>
    </main>
  )
}
