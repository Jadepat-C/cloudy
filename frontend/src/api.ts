import { tell } from './ui'
export class ApiError extends Error {
  code: string
  constructor(code: string) {
    super(code)
    this.code = code
  }
}

export async function api<T = unknown>(path: string, body?: unknown, method = body === undefined ? 'GET' : 'POST'): Promise<T> {
  const res = await fetch(`/api${path}`, {
    method,
    headers: body === undefined ? {} : { 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  const data = await res.json().catch(() => null)
  if (!res.ok) {
    // not for /me: that is the request that answers the event, so it would call itself forever
    if (res.status === 401 && data?.error === 'unauthorized' && path !== '/me') window.dispatchEvent(new Event('cloudy:signed-out'))
    throw new ApiError(data?.error ?? 'internal')
  }
  return data as T
}

const messages: Record<string, string> = {
  bad_login: 'Wrong username or password.',
  totp_invalid: 'That code is not valid.',
  too_many_attempts: 'Too many attempts. Try again in a few minutes.',
  bad_setup_code: 'Wrong setup code.',
  bad_display_name: 'Display names are up to 64 characters on one line.',
  bad_picture: 'That picture could not be used. Try another one.',
  bad_username: 'Usernames are 2 to 32 characters: a-z, 0-9, dot, dash, underscore.',
  password_length: 'Passwords need at least 8 characters.',
  wrong_password: 'Wrong password.',
  already_exists: 'Something with that name is already there.',
  bad_name: "That name can't be used.",
  storage_full: 'There is not enough space.',
  not_found: "That isn't there any more.",
  forbidden: "You don't have permission for that.",
  not_mounted: 'The storage disk is not available.',
  no_such_user: 'There is no such person.',
  no_such_group: 'There is no such group.',
  no_such_role: 'That role no longer exists.',
  bad_url: 'That is not a web address.',
  private_folder: 'The private folder only holds files encrypted on its own page, and nothing is moved into or out of it.',
  private_folder_exists: 'The private folder is already set up. Reload the page.',
  private_folder_in_use: 'There is already a folder called Private.encrypted with files in it. Rename it first.',
  cant_share_this: "This can't be shared.",
  import_started: 'The import has started; progress is shown below.',
  import_running: 'An import is already running.',
  google_not_set_up: 'Google import is not set up.',
  too_big_to_edit: 'This file is too big to edit here.',
  not_utf8: "This file isn't UTF-8 text, so it can't be edited here.",
  bad_email: 'That is not an email address.',
  bad_announcement: 'Keep the message under 500 characters.',
  email_taken: 'Another account already uses that email address.',
  email_unconfirmed: 'Their email address is not confirmed yet. Save it for them under Edit first.',
  no_mail: 'Email isn’t set up on this server. An admin sets it under Admin → Email.',
  link_expired: 'This link has been used, has expired, or the address has changed. Ask for a new one.',
  reset_off: 'Passwords can’t be reset by email on this server. Ask an admin.',
  choose_heir: 'Choose who gets their files.',
  password_change_required: 'Choose your own password first.',
  smtp_host: 'Enter the mail server.',
  smtp_password_again: 'Type the password again: the server, port, encryption or username changed.',
  not_a_document: "That file can't be opened in the editor.",
  not_yourself: 'Use the settings above for your own account.',
  password_off: 'Password sign-in is switched off.',
  passkeys_off: 'Passkeys are switched off.',
  passkey_refused: 'That passkey was not accepted.',
  would_lock_out: 'No administrator could sign in any more. Set up another way for one first.',
  last_way_in: "That is your only way to sign in.",
  sign_in_again: 'For your safety, sign out and in again first, then retry.',
  totp_off: 'Two-factor sign-in is switched off on this server.',
  invites_off: 'Invites are switched off.',
  email_by_admin: 'Only an admin can change your email address here.',
  sso_issuer_https: 'The provider address must start with https://',
  sso_incomplete: 'Fill in the address, client ID and secret.',
  sso_unreachable: "The sign-in provider can't be reached.",
  sso_bad_issuer: "No sign-in provider answers at that issuer address. Check it: Google's is https://accounts.google.com.",
  sso_trust_multitenant: "This provider serves many organisations, so its addresses can't be trusted.",
  sso_off: 'That way of signing in is switched off.',
  sso_failed: 'Signing in did not work. Try again.',
  no_account: 'There is no account for you here. Ask for an invite, or connect the provider from Profile → Security.',
  account_disabled: 'This account is deactivated.',
  email_unverified: 'The provider did not confirm your email address.',
  domain_not_allowed: "Your email domain isn't allowed here.",
  linked_elsewhere: 'That provider account is already connected to someone else.',
  linked: 'Connected.',
  expired: 'That took too long. Try again.',
  cancelled: 'Signing in was cancelled.',
  locked: "It's locked, or holds something that is. Unlock it first.",
  changed: 'It was changed in the meantime. Close it and open it again.',
  view_only: "It's locked as view only. Unlock it first.",
  bad_tag: 'A tag needs a name of up to 50 characters.',
  tag_exists: 'There is already a tag with that name.',
  too_many_tags: 'A file can have 20 tags at most.',
}
export const codeText = (code: string) => messages[code] ?? `Something went wrong (${code}).`
export const errorText = (e: unknown) => (e instanceof ApiError ? codeText(e.code) : 'Something went wrong.')
export const fail = (e: unknown) => tell(errorText(e), { bad: true })

export type Node = { id: string; path: string; name: string; is_dir: boolean; size: number; modified: number; favourite?: boolean; tags?: string[]; thumb?: boolean; locked?: boolean; view_only?: boolean }
export type Found = Node & { root: string | null; download: boolean; snippet?: string | null }
export type Listing = { id: string; perms: Perm[]; entries: Node[]; locked: boolean; may_lock: boolean }
export type Perm = 'read' | 'download' | 'comment' | 'write' | 'manage' | 'share'
export type Shared = Node & { root: string | null; perms: Perm[]; owner?: string | null; changed?: number }
export type Trashed = { id: string; path: string; name: string; is_dir: boolean; size: number; deleted: number; purge: boolean }
export type Version = { id: string; size: number; created: number }
export type Me = { email_verified: boolean; must_change: boolean; display_name: string; color: string; theme: Theme; avatar: string | null; username: string; is_admin: boolean; totp: boolean; email: string | null; notify_email: boolean; office: boolean; mail: boolean; video_convert: boolean; has_password: boolean; password_login: boolean; passkey_login: boolean; totp_allowed: boolean; own_email: boolean }
export type Theme = 'system' | 'light' | 'dark'
/** Follows the account; remembered here so the next visit doesn't flash the other one. */
export function applyTheme(theme: Theme) {
  localStorage.setItem('theme', theme)
  if (theme === 'system') delete document.documentElement.dataset.theme
  else document.documentElement.dataset.theme = theme
}
applyTheme((localStorage.getItem('theme') as Theme | null) ?? 'system')

export type SignInOptions = { needed: boolean; signup: boolean; password: boolean; passkeys: boolean; invites: boolean; reset: boolean; providers: { id: string; label: string }[] }

/** What this server can do; set once someone is signed in. */
export const features = { office: false, videoConvert: false }
/** Opened in the document editor, when there is one. PDF and plain text have the viewer. */
export const isOffice = (name: string) => /\.(docx?|xlsx?|pptx?|od[tsp]|rtf)$/i.test(name)
/** Everything the editor can open, whether or not there is also a viewer for it. */
export const isDocument = (name: string) => isOffice(name) || /\.(txt|csv|pdf)$/i.test(name)
/** Whether a click goes to the editor: office files, and for people who may only look, anything it can show. */
export const opensInEditor = (name: string, download: boolean) => features.office && (isOffice(name) || (!download && isDocument(name)))

/** A phone, tablet or very narrow window: the free document editor only shows files there, it can't change them. */
export const handheld = () =>
  /Android|iPhone|iPad|iPod|Mobile/i.test(navigator.userAgent) || (/Mac/.test(navigator.userAgent) && navigator.maxTouchPoints > 1) || innerWidth < 700

const KINDS = {
  image: /\.(jpe?g|png|gif|webp|avif|heic|heif|tiff?|bmp)$/i,
  raw: /\.(dng|cr2|cr3|nef|arw|raf|orf|rw2|pef|srw)$/i,
  video: /\.(mp4|m4v|mov|mkv|webm|avi|mpg|mpeg|ts|flv|wmv|3gp)$/i,
  audio: /\.(mp3|m4a|aac|ogg|oga|opus|wav|flac)$/i,
  pdf: /\.pdf$/i,
  text: /\.(txt|md|markdown|csv|tsv|json|xml|ya?ml|toml|ini|conf|log|rs|py|js|jsx|tsx|java|c|h|cpp|hpp|cs|go|rb|php|sh|sql|css|html?|svg|tex|srt)$/i,
}
export const fileKind = (name: string) => (Object.keys(KINDS) as (keyof typeof KINDS)[]).find((k) => KINDS[k].test(name))
export const thumbUrl = (n: { id: string; modified: number }, preview = false) => `/api/thumb/${n.id}?v=${n.modified}${preview ? '&size=preview' : ''}`

export function size(n: number) {
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let i = 0
  while (n >= 1000 && i < units.length - 1) {
    n /= 1000
    i++
  }
  return `${i && n < 10 ? n.toFixed(1) : Math.round(n)} ${units[i]}`
}
export const when = (ms: number) => new Date(ms).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })
/** For lists: the time today, otherwise just the day. */
export function day(ms: number) {
  const d = new Date(ms)
  const now = new Date()
  const days = Math.round((new Date(now.toDateString()).getTime() - new Date(d.toDateString()).getTime()) / 86_400_000)
  const time = d.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })
  if (days === 0) return `Today ${time}`
  if (days === 1) return `Yesterday ${time}`
  return d.toLocaleDateString(undefined, { day: 'numeric', month: 'short', ...(d.getFullYear() !== now.getFullYear() && { year: 'numeric' }) })
}

/** `root` is a shared item's id; null is one's own folder. */
export const query = (root: string | null, path: string) => `${root ? `root=${root}&` : ''}path=${encodeURIComponent(path)}`
export const contentUrl = (root: string | null, path: string) => `/api/content?${query(root, path)}`
export const join = (dir: string, name: string) => (dir ? `${dir}/${name}` : name)
export const hashFor = (root: string | null, path: string) =>
  `#/${root ? `s/${root}` : 'files'}/${path.split('/').map(encodeURIComponent).join('/')}`
