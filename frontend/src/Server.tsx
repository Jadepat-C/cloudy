import { useEffect, useState, type FormEvent, type ReactNode } from 'react'
import { CheckCircle2, ExternalLink, XCircle } from 'lucide-react'
import { api, day, fail, size, when } from './api'
import { Field, Rows } from './elements'
import { useAction } from './ui'

type Storage = { disk_total: number; disk_free: number; files: number; trash: number; versions: number; folders: { name: string; bytes: number; files: number; limit: number | null }[] }

function Stat({ label, value, sub }: { label: string; value: string; sub?: string }) {
  return (
    <div className="flex items-baseline justify-between gap-3 border-b border-line py-1.5 text-sm last:border-0">
      <span className="text-muted">{label}</span>
      <span className="text-right">
        <span className="font-medium tabular-nums">{value}</span>
        {sub && <span className="block text-xs text-muted">{sub}</span>}
      </span>
    </div>
  )
}

/** A titled box on the Storage and System tabs. */
function Box({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="sheet p-4">
      <h2 className="mb-2 font-semibold">{title}</h2>
      {children}
    </section>
  )
}

function Bar({ share }: { share: number }) {
  return (
    <div className="h-2 overflow-hidden rounded-full bg-hover">
      <div className={`h-full rounded-full ${share >= 1 ? 'bg-danger' : share >= 0.8 ? 'bg-amber-500' : 'bg-accent'}`} style={{ width: `${Math.min(100, share * 100)}%` }} />
    </div>
  )
}

export function StorageTab() {
  const [s, setS] = useState<Storage | null>(null)
  useEffect(() => void api<Storage>('/admin/storage').then(setS, fail), [])
  if (!s) return null
  const used = s.disk_total - s.disk_free
  return (
    <div className="max-w-2xl space-y-6">
      <section className="sheet p-4">
        <div className="flex flex-wrap items-baseline justify-between gap-2">
          <h2 className="font-semibold">Disk</h2>
          <span className="text-sm text-muted">
            {size(used)} of {size(s.disk_total)} used, {size(s.disk_free)} free
          </span>
        </div>
        <div className="mt-3">
          <Bar share={used / (s.disk_total || 1)} />
        </div>
        <div className="mt-2">
          <Stat label="Files" value={size(s.files)} />
          <Stat label="In trash" value={size(s.trash)} />
          <Stat label="Earlier versions" value={size(s.versions)} />
        </div>
        <p className="mt-3 text-xs text-muted">The disk figure counts everything on it, not only Cloudy.</p>
      </section>
      <section>
        <h2 className="mb-2 font-semibold">Biggest folders</h2>
        <Rows empty="No files yet.">
          {s.folders.map((f) => (
            <li key={f.name} className="space-y-1 px-4 py-2.5">
              <div className="flex items-center gap-3">
                <span className="min-w-0 flex-1 truncate">{f.name}</span>
                <span className="text-xs text-muted">{f.files === 1 ? '1 file' : `${f.files} files`}</span>
                <span className="text-right tabular-nums">
                  {size(f.bytes)}
                  {f.limit != null && <span className="text-muted"> of {size(f.limit)}</span>}
                </span>
              </div>
              {f.limit != null && <Bar share={f.bytes / (f.limit || 1)} />}
            </li>
          ))}
        </Rows>
        <p className="mt-2 text-xs text-muted">Limits are set under Team folders.</p>
      </section>
    </div>
  )
}

type System = {
  version: string
  latest: { version: string; url: string } | null
  started: number | null
  email: { enabled: boolean; last: { at: number; ok: boolean; error: string | null } | null }
  users: number
  active: number
  files: number
  database: number
  postgres: string
  migrations: number
  worker: boolean | null
  office: boolean | null
}
export type Notice = { id: string; text: string; level: 'info' | 'warning'; until: number | null }

const newer = (a: string, b: string) => a.localeCompare(b, undefined, { numeric: true }) > 0
const service = (up: boolean | null) => (up === null ? 'Not set up' : up ? 'Running' : 'Not answering')

// for a datetime-local field, which speaks local time without a zone
const local = (ms: number) => new Date(ms - new Date(ms).getTimezoneOffset() * 60000).toISOString().slice(0, 16)

function AnnouncementCard() {
  const [text, setText] = useState('')
  const [level, setLevel] = useState<Notice['level']>('info')
  const [until, setUntil] = useState('')
  const [live, setLive] = useState(false)
  const { message, run } = useAction()
  useEffect(
    () =>
      void api<Notice | null>('/announcement').then((n) => {
        if (!n) return
        setText(n.text)
        setLevel(n.level)
        setUntil(n.until ? local(n.until) : '')
        setLive(true)
      }, fail),
    [],
  )
  const save = (value: string) =>
    run(async () => {
      await api('/admin/announcement', { text: value, level, until: until ? new Date(until).getTime() : null })
      setText(value)
      setLive(!!value.trim())
      dispatchEvent(new Event('cloudy:announcement'))
      return value.trim() ? 'Shown to everyone signed in.' : 'Taken down.'
    })
  const submit = (e: FormEvent) => {
    e.preventDefault()
    save(text)
  }
  return (
    <section className="sheet p-4 md:col-span-2">
      <h2 className="mb-2 font-semibold">Announcement</h2>
      <form className="space-y-3" onSubmit={submit}>
        <textarea className="field" rows={3} maxLength={500} aria-label="Message" placeholder="A message for everyone, e.g. planned downtime" value={text} onChange={(e) => setText(e.target.value)} required />
        <div className="flex flex-wrap items-end gap-3">
          <Field label="Style">
            <select className="field !w-auto" value={level} onChange={(e) => setLevel(e.target.value as Notice['level'])}>
              <option value="info">Information</option>
              <option value="warning">Warning</option>
            </select>
          </Field>
          <Field label="Until (optional)">
            <input className="field !w-auto" type="datetime-local" value={until} onChange={(e) => setUntil(e.target.value)} />
          </Field>
          <div className="ml-auto flex gap-2">
            {live && (
              <button type="button" className="btn" onClick={() => save('')}>
                Take it down
              </button>
            )}
            <button className="btn-primary">Show it</button>
          </div>
        </div>
      </form>
      {message && <p className="mt-2 text-sm">{message}</p>}
    </section>
  )
}

const good = 'inline-flex items-center gap-1 text-[light-dark(#15803d,#4ade80)]'

export function SystemTab() {
  const [s, setS] = useState<System | null>(null)
  useEffect(() => void api<System>('/admin/system').then(setS, fail), [])
  return (
    <div className="grid max-w-4xl gap-4 md:grid-cols-2">
      <AnnouncementCard />
      {s && (
        <>
          <Box title="Version">
            <p className="text-2xl font-semibold tabular-nums">{s.version}</p>
            <p className="mt-2 text-sm">
              {!s.latest ? (
                <span className="text-muted">Couldn’t check for a newer release.</span>
              ) : newer(s.latest.version, s.version) ? (
                <a className="inline-flex items-center gap-1 font-medium text-[light-dark(#b45309,#fbbf24)] hover:underline" href={s.latest.url} target="_blank" rel="noreferrer">
                  Version {s.latest.version} is available <ExternalLink size={12} aria-hidden />
                </a>
              ) : (
                <span className={good}>
                  <CheckCircle2 size={14} aria-hidden /> Up to date
                </span>
              )}
            </p>
            {s.started && <p className="mt-1 text-xs text-muted">Running since {when(s.started)}</p>}
          </Box>
          <Box title="Email">
            <p className="text-sm">
              {!s.email.enabled ? (
                <span className="text-muted">Not set up.</span>
              ) : !s.email.last ? (
                <span className="text-muted">Set up. Nothing sent since the server started.</span>
              ) : s.email.last.ok ? (
                <span className={good}>
                  <CheckCircle2 size={14} aria-hidden /> Last message sent {day(s.email.last.at)}
                </span>
              ) : (
                <span className="text-danger">
                  <span className="inline-flex items-center gap-1">
                    <XCircle size={14} aria-hidden /> Sending failed {day(s.email.last.at)}
                  </span>
                  <span className="mt-1 block font-mono text-xs break-words">{s.email.last.error}</span>
                </span>
              )}
            </p>
            <a className="mt-2 inline-block text-xs text-accent hover:underline" href="#/admin/email">
              Email settings
            </a>
          </Box>
          <Box title="Usage">
            <Stat label="Users" value={`${s.users}`} sub={`${s.active} signed in during the last 30 days`} />
            <Stat label="Files" value={s.files.toLocaleString()} />
          </Box>
          <Box title="Services">
            <Stat label="Database" value={size(s.database)} sub={`PostgreSQL ${s.postgres.split(' ')[0]}, ${s.migrations} migrations`} />
            <Stat label="Previews and search" value={service(s.worker)} />
            <Stat label="Document editor" value={service(s.office)} />
          </Box>
        </>
      )}
    </div>
  )
}
