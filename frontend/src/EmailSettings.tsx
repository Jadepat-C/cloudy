import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { Send } from 'lucide-react'
import { api, errorText, fail, type Me } from './api'
import { useAction } from './ui'

type Settings = { enabled: boolean; host: string; port: number; security: string; username: string; has_password: boolean; from_email: string; from_name: string; from_environment: boolean }

/** The mail server Cloudy sends through, and a message to check it. */
export function EmailSettings({ me }: { me: Me }) {
  const [data, setData] = useState<Settings | null>(null)
  const load = useCallback(() => void api<Settings>('/admin/email').then(setData, fail), [])
  useEffect(load, [load])
  return data && <Form saved={data} me={me} reload={load} />
}

function Form({ saved, me, reload }: { saved: Settings; me: Me; reload: () => void }) {
  const [f, setF] = useState(saved)
  const [password, setPassword] = useState('')
  const [to, setTo] = useState(me.email ?? '')
  const [sending, setSending] = useState(false)
  const [result, setResult] = useState<{ ok: boolean; error?: string } | null>(null)
  const { message, run } = useAction()
  const set = (p: Partial<Settings>) => setF({ ...f, ...p })

  const save = (e: FormEvent) => {
    e.preventDefault()
    setResult(null)
    run(async () => {
      const { enabled, host, port, security, username, from_email, from_name } = f
      await api('/admin/email', { enabled, host, port, security, username, from_email, from_name, password: password || undefined })
      setPassword('')
      reload()
      return 'Saved.'
    })
  }
  const test = async (e: FormEvent) => {
    e.preventDefault()
    setSending(true)
    setResult(null)
    try {
      setResult(await api<{ ok: boolean; error?: string }>('/admin/email/test', { to }))
    } catch (err) {
      setResult({ ok: false, error: errorText(err) })
    }
    setSending(false)
  }
  const label = 'block space-y-1 text-sm'
  return (
    <div className="max-w-xl space-y-4">
      <p className="px-1 text-sm text-muted">Cloudy emails people when something is shared with them or they are mentioned. Each person adds their address under Profile → Notifications.</p>
      {saved.from_environment && <p className="sheet p-4 text-sm">Email is currently set by the server’s SMTP_URL. Saving here replaces it.</p>}
      <form className="sheet space-y-4 p-5" onSubmit={save}>
        <label className="flex items-center gap-2 text-sm font-medium">
          <input type="checkbox" checked={f.enabled} onChange={(e) => set({ enabled: e.target.checked })} /> Send email
        </label>
        <div className="grid grid-cols-[1fr_7rem] gap-3">
          <label className={label}>
            <span className="font-medium">Server</span>
            <input className="field" value={f.host} placeholder="smtp.example.com" autoCapitalize="none" onChange={(e) => set({ host: e.target.value })} />
          </label>
          <label className={label}>
            <span className="font-medium">Port</span>
            <input className="field" type="number" min={1} max={65535} required value={f.port || ''} onChange={(e) => set({ port: Number(e.target.value) })} />
          </label>
        </div>
        <label className={label}>
          <span className="font-medium">Encryption</span>
          <select className="field" value={f.security} onChange={(e) => set({ security: e.target.value, port: e.target.value === 'tls' ? 465 : e.target.value === 'starttls' ? 587 : f.port })}>
            <option value="starttls">STARTTLS (usually port 587)</option>
            <option value="tls">SSL/TLS (usually port 465)</option>
            <option value="none">None: only for a server on your own network</option>
          </select>
        </label>
        <div className="grid gap-3 sm:grid-cols-2">
          <label className={label}>
            <span className="font-medium">Username</span>
            <input className="field" value={f.username} autoComplete="off" autoCapitalize="none" onChange={(e) => set({ username: e.target.value })} />
          </label>
          <label className={label}>
            <span className="font-medium">Password</span>
            <input className="field" type="password" value={password} autoComplete="new-password" placeholder={saved.has_password ? 'Saved. Type to replace' : ''} onChange={(e) => setPassword(e.target.value)} />
          </label>
        </div>
        <div className="grid gap-3 sm:grid-cols-2">
          <label className={label}>
            <span className="font-medium">From address</span>
            <input className="field" type="email" value={f.from_email} placeholder="cloudy@example.com" onChange={(e) => set({ from_email: e.target.value })} />
          </label>
          <label className={label}>
            <span className="font-medium">From name</span>
            <input className="field" value={f.from_name} placeholder="Cloudy" onChange={(e) => set({ from_name: e.target.value })} />
          </label>
        </div>
        <button className="btn-primary">Save</button>
        {message && <p className="text-sm">{message}</p>}
      </form>
      <form className="sheet space-y-3 p-5" onSubmit={test}>
        <h2 className="font-semibold">Send a test email</h2>
        <p className="text-sm text-muted">Uses the saved settings.</p>
        <div className="flex gap-2">
          <input className="field min-w-0 flex-1" type="email" required aria-label="Send the test to" placeholder="you@example.com" value={to} onChange={(e) => setTo(e.target.value)} />
          <button className="btn shrink-0" disabled={sending}>
            <Send size={15} aria-hidden /> {sending ? 'Sending…' : 'Send test'}
          </button>
        </div>
        {result && (
          <p className={`text-sm break-words ${result.ok ? '' : 'text-danger'}`} role="status">
            {result.ok ? 'Sent. Check the inbox, and the spam folder.' : `Not sent: ${result.error}`}
          </p>
        )}
      </form>
    </div>
  )
}
