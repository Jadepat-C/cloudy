import { useEffect, useState } from 'react'
import { RefreshCw } from 'lucide-react'
import { api, errorText, size, when } from './api'

type Entry = { id: string; at: number; actor: string; kind: string; target: string; detail: string; ip: string | null }

const TOPICS = [
  ['', 'Everything'],
  ['signin', 'Sign-ins'],
  ['failed', 'Failed sign-ins'],
  ['account', 'Account security'],
  ['people', 'People and groups'],
  ['sharing', 'Sharing and deleting'],
  ['settings', 'Server settings'],
] as const

const WORDS: Record<string, (e: Entry) => string> = {
  sign_in: (e) => `signed in with ${e.detail}`,
  session_ended: (e) => `signed out ${e.detail || 'one of their other browsers'}`,
  announcement_saved: (e) => (e.detail ? 'took down the announcement' : 'posted an announcement'),
  sign_out: () => 'signed out',
  sign_in_failed: (e) => `Failed sign-in${e.target ? ` for ${e.target}` : ''} (${e.detail})`,
  link_password_failed: (e) => `Wrong password on a public link to ${e.target}`,
  password_changed: () => 'changed their password',
  twofa_enabled: () => 'turned on two-factor sign-in',
  twofa_disabled: () => 'turned off two-factor sign-in',
  recovery_code_used: () => 'used a recovery code',
  passkey_added: (e) => `added the passkey “${e.detail}”`,
  passkey_removed: () => 'removed a passkey',
  sso_linked: (e) => `connected ${e.detail}`,
  sso_unlinked: () => 'disconnected a single sign-on provider',
  app_password_created: (e) => `made an app password for “${e.target}”`,
  app_password_removed: (e) => `revoked the app password for “${e.target}”`,
  private_passphrase_set: (e) => (e.detail === 'folder created' ? 'set up their private folder' : 'changed their private folder passphrase'),
  user_created: (e) => `created the account ${e.target}${e.detail && ` (${e.detail})`}`,
  user_updated: (e) => `changed the account ${e.target}: ${e.detail}`,
  invite_created: () => 'made an invite link',
  group_saved: (e) => `saved the group ${e.target} (${e.detail || 'no members'})`,
  group_deleted: (e) => `deleted the group ${e.target}`,
  quota_set: (e) => `set the limit for ${e.target} to ${e.detail === 'no limit' ? 'none' : size(parseInt(e.detail, 10))}`,
  team_created: (e) => `made the team folder ${e.target}`,
  share_added: (e) => `shared ${e.target} ${e.detail}`,
  share_removed: (e) => `stopped sharing ${e.target} ${e.detail}`,
  link_changed: (e) => `changed the public link to ${e.target} to ${e.detail}`,
  link_created: (e) => `made a public ${e.detail} link to ${e.target}`,
  link_removed: (e) => `removed a public link to ${e.target}`,
  trash_purged: (e) => `deleted ${e.target} for good`,
  locked: (e) => `locked ${e.target}${e.detail && ` as ${e.detail}`}`,
  unlocked: (e) => `unlocked ${e.target}`,
  signin_settings: (e) => `turned ${e.detail} the setting “${e.target.replaceAll('_', ' ')}”`,
  sso_provider_saved: (e) => `${e.detail} the sign-in provider ${e.target}`,
  sso_provider_removed: (e) => `removed the sign-in provider ${e.target}`,
  role_saved: (e) => `saved the role ${e.target}`,
  role_removed: (e) => `removed the role ${e.target}`,
  webhook_added: (e) => `added a webhook to ${e.target}`,
  webhook_removed: () => 'removed a webhook',
  google_client_set: () => 'changed the Google Drive client',
}

export function AuditLog() {
  const [topic, setTopic] = useState('')
  const [entries, setEntries] = useState<Entry[] | null>(null)
  const [more, setMore] = useState(false)
  const [error, setError] = useState('')
  const load = (before?: string) => {
    setError('')
    return api<{ entries: Entry[]; more: boolean }>(`/admin/audit?topic=${topic}${before ? `&before=${before}` : ''}`).then(
      (page) => {
        setEntries((old) => (before ? [...(old ?? []), ...page.entries] : page.entries))
        setMore(page.more)
      },
      (e) => setError(errorText(e)),
    )
  }
  useEffect(() => {
    setEntries(null)
    load()
  }, [topic])
  return (
    <div className="space-y-4">
      <p className="text-sm text-muted">Sign-ins and changes to accounts, sharing and settings, kept for a year. What happens to a file is in that file’s details.</p>
      <div className="flex flex-wrap gap-2">
        <select className="field !w-auto" aria-label="Show" value={topic} onChange={(e) => setTopic(e.target.value)}>
          {TOPICS.map(([value, label]) => (
            <option key={value} value={value}>
              {label}
            </option>
          ))}
        </select>
        <button type="button" className="btn" onClick={() => load()}>
          <RefreshCw size={14} aria-hidden /> Refresh
        </button>
      </div>
      {error && <p className="text-sm text-danger">{error}</p>}
      {entries?.length === 0 && <p className="text-sm text-muted">Nothing recorded yet.</p>}
      {!!entries?.length && (
        <ul className="divide-y divide-line rounded-lg border border-line bg-paper">
          {entries.map((e) => (
            <li key={e.id} className="flex flex-wrap items-baseline gap-x-3 gap-y-0.5 px-4 py-2.5 text-sm">
              <span className="w-36 shrink-0 text-xs text-muted tabular-nums">{when(e.at)}</span>
              <span className={`min-w-0 flex-1 basis-60 break-words ${e.kind.endsWith('_failed') ? 'text-danger' : ''}`}>
                {e.actor && <span className="font-medium">{e.actor} </span>}
                {(WORDS[e.kind] ?? (() => e.kind))(e)}
              </span>
              {e.ip && <span className="font-mono text-xs text-muted">{e.ip}</span>}
            </li>
          ))}
        </ul>
      )}
      {more && (
        <button type="button" className="btn" onClick={() => load(entries?.at(-1)?.id)}>
          Show older
        </button>
      )}
    </div>
  )
}
