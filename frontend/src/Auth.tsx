import { useEffect, useState, type FormEvent, type ReactNode } from 'react'
import { Moon, Sun } from 'lucide-react'
import { api, ApiError, applyTheme, errorText, type SignInOptions } from './api'
import { Field, PasswordInput } from './elements'
import { passkeySignIn, passkeysWork } from './passkeys'

/** Sign in, create the first admin, or create an account (open sign-up or an invite). */
export function SignIn({ setup, options, invite, failed, onDone }: { setup: boolean; options: SignInOptions; invite: string; failed: string; onDone: () => void }) {
  const [form, setForm] = useState({ username: '', password: '', code: '' })
  const [creating, setCreating] = useState(!!invite)
  const [needCode, setNeedCode] = useState(false)
  const [error, setError] = useState(failed)
  const [busy, setBusy] = useState(false)
  const [forgot, setForgot] = useState(false)
  const [sent, setSent] = useState(false)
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

  const askLink = async (e: FormEvent) => {
    e.preventDefault()
    setBusy(true)
    setError('')
    try {
      await api('/auth/forgot', { login: form.username })
      setSent(true)
    } catch (err) {
      setError(errorText(err))
    } finally {
      setBusy(false)
    }
  }

  if (forgot)
    return (
      <Box onSubmit={askLink}>
        {sent ? (
          <p className="text-sm" role="status">
            If that account has an email address, a link to choose a new password is on its way. It works for an hour.
          </p>
        ) : (
          <>
            <p className="text-sm text-muted">We’ll email you a link to choose a new password.</p>
            <Field label="Username or email">
              <input className="field" autoComplete="username" autoCapitalize="none" value={form.username} onChange={set('username')} required autoFocus />
            </Field>
            {error && <p className="text-sm text-danger">{error}</p>}
            <button className="btn-primary w-full" disabled={busy}>
              Email me a link
            </button>
          </>
        )}
        <button type="button" className="w-full cursor-pointer text-sm underline" onClick={() => (setForgot(false), setSent(false), setError(''))}>
          Back to sign in
        </button>
      </Box>
    )

  return (
    <Box onSubmit={submit}>
        {setup && <p className="text-sm text-muted">Create the first administrator. The setup code is in the server log.</p>}
        {password && (
          <>
            {setup && (
              <Field label="Setup code">
                <input className="field font-mono" autoComplete="off" spellCheck={false} value={form.code} onChange={set('code')} required />
              </Field>
            )}
            <Field label={register ? 'Username' : 'Username or email'}>
              <input className="field" autoComplete="username" autoCapitalize="none" value={form.username} onChange={set('username')} required />
            </Field>
            <Field label="Password" hint={register ? 'At least 8 characters.' : undefined}>
              <PasswordInput aria-label="Password" autoComplete={register ? 'new-password' : 'current-password'} value={form.password} onChange={set('password')} required />
            </Field>
            {needCode && (
              <Field label="6-digit or recovery code">
                <input className="field font-mono" autoComplete="one-time-code" autoFocus value={form.code} onChange={set('code')} required />
              </Field>
            )}
          </>
        )}
        {error && <p className="text-sm text-danger">{error}</p>}
        {password && (
          <button className="btn-primary w-full" disabled={busy}>
            {register ? 'Create account' : 'Sign in'}
          </button>
        )}
        {!setup && !invite && options.passkeys && passkeysWork() && (
          <button
            type="button"
            className="btn w-full"
            onClick={() =>
              passkeySignIn().then(onDone, (e) => setError(e instanceof ApiError ? errorText(e) : 'No passkey was used.'))
            }
          >
            Sign in with a passkey
          </button>
        )}
        {!setup &&
          options.providers.map((p) => (
            <a key={p.id} className="btn w-full" href={`/api/auth/sso/start?provider=${encodeURIComponent(p.id)}${invite ? `&invite=${encodeURIComponent(invite)}` : ''}`}>
              {invite ? 'Join' : 'Sign in'} with {p.label}
            </a>
          ))}
        {password && options.reset && !register && (
          <button type="button" className="w-full cursor-pointer text-sm underline" onClick={() => (setForgot(true), setError(''))}>
            Forgot password?
          </button>
        )}
        {password && options.signup && !setup && !invite && (
          <button type="button" className="w-full cursor-pointer text-sm underline" onClick={() => setCreating(!creating)}>
            {creating ? 'I already have an account' : 'Create an account'}
          </button>
        )}
    </Box>
  )
}

/** The card in the middle of the page that signing in and its side steps are on. */
function Box({ onSubmit, children }: { onSubmit?: (e: FormEvent) => void; children: ReactNode }) {
  const [theme, setTheme] = useState(() => document.documentElement.dataset.theme)
  const dark = theme ? theme === 'dark' : matchMedia('(prefers-color-scheme: dark)').matches
  return (
    <main className="grid min-h-dvh place-items-center p-4">
      <button
        type="button"
        className="btn btn-sm fixed top-4 right-4 !border-transparent !bg-transparent hover:!bg-hover"
        aria-label={dark ? 'Use the light theme' : 'Use the dark theme'}
        onClick={() => {
          const next = dark ? 'light' : 'dark'
          applyTheme(next)
          setTheme(next)
        }}
      >
        {dark ? <Sun size={15} /> : <Moon size={15} />}
      </button>
      <form onSubmit={onSubmit ?? ((e) => e.preventDefault())} className="w-full max-w-sm space-y-4 rounded-xl border border-line bg-paper p-6 shadow">
        <h1 className="flex items-center gap-3 text-lg font-semibold">
          <img src="/icon.svg" alt="" className="size-9 rounded-lg" /> Cloudy
        </h1>
        {children}
      </form>
    </main>
  )
}

const back = (
  <a className="block text-center text-sm underline" href="#/">
    Go to Cloudy
  </a>
)

function TwoPasswords({ action, save }: { action: string; save: (password: string) => Promise<void> }) {
  const [password, setPassword] = useState('')
  const [again, setAgain] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const submit = async () => {
    if (password !== again) return setError('The two passwords differ.')
    setBusy(true)
    setError('')
    try {
      await save(password)
    } catch (err) {
      setError(errorText(err))
    }
    setBusy(false)
  }
  return (
    <>
      <Field label="New password" hint="At least 8 characters.">
        <PasswordInput aria-label="New password" autoComplete="new-password" minLength={8} value={password} onChange={(e) => setPassword(e.target.value)} />
      </Field>
      <Field label="Confirm new password">
        <PasswordInput aria-label="The same again" autoComplete="new-password" value={again} onChange={(e) => setAgain(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && (e.preventDefault(), void submit())} />
      </Field>
      {error && <p className="text-sm text-danger">{error}</p>}
      <button type="button" className="btn-primary w-full" disabled={busy || password.length < 8} onClick={() => void submit()}>
        {action}
      </button>
    </>
  )
}

/** Where the emailed link to choose a password lands. */
export function ResetPassword({ token }: { token: string }) {
  const [done, setDone] = useState('')
  return (
    <Box>
      {done ? (
        <>
          <p className="text-sm" role="status">
            Password saved. Sign in as <b>{done}</b> with it.
          </p>
          {back}
        </>
      ) : (
        <>
          <p className="text-sm text-muted">Choose a new password.</p>
          <TwoPasswords action="Save password" save={async (password) => setDone((await api<{ username: string }>('/auth/reset', { token, password })).username)} />
          {back}
        </>
      )}
    </Box>
  )
}

/** Where the link confirming an address lands. A button, not on opening: mail scanners open links too. */
export function ConfirmEmail({ token }: { token: string }) {
  const [state, setState] = useState('')
  useEffect(() => setState(''), [token])
  return (
    <Box>
      {state ? (
        <p className="text-sm" role="status">
          {state}
        </p>
      ) : (
        <button type="button" className="btn-primary w-full" onClick={() => api('/auth/confirm-email', { token }).then(() => setState('Your email address is confirmed.'), (e) => setState(errorText(e)))}>
          Confirm my email address
        </button>
      )}
      {back}
    </Box>
  )
}

/** Shown instead of everything else to someone whose password was set by an admin. */
export function ChoosePassword({ onDone, onSignOut }: { onDone: () => void; onSignOut: () => void }) {
  return (
    <Box>
      <p className="text-sm text-muted">Your password was set by an admin. Choose your own to continue.</p>
      <TwoPasswords action="Save and continue" save={async (password) => (await api('/me/password', { new: password }), onDone())} />
      <button type="button" className="w-full cursor-pointer text-sm underline" onClick={onSignOut}>
        Sign out
      </button>
    </Box>
  )
}
