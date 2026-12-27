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
  bad_email: 'That is not an email address.',
  not_a_document: "That file can't be opened in the editor.",
  not_yourself: 'Use the settings above for your own account.',
}
export const errorText = (e: unknown) => (e instanceof ApiError ? (messages[e.code] ?? `Something went wrong (${e.code}).`) : 'Something went wrong.')
export const fail = (e: unknown) => alert(errorText(e))

export type Node = { id: string; path: string; name: string; is_dir: boolean; size: number; modified: number; favourite?: boolean; tags?: string[] }
export type Listing = { id: string; perms: Perm[]; entries: Node[] }
export type Perm = 'read' | 'download' | 'comment' | 'write' | 'share'
export type Shared = Node & { root: string | null; perms: Perm[]; owner?: string | null }
export type Trashed = { id: string; path: string; name: string; is_dir: boolean; size: number; deleted: number }
export type Version = { id: string; size: number; created: number }
export type Me = { username: string; is_admin: boolean; totp: boolean; email: string | null; notify_email: boolean; office: boolean; mail: boolean }

/** What this server can do; set once someone is signed in. */
export const features = { office: false }
export const isDocument = (name: string) => /\.(docx?|xlsx?|pptx?|od[tsp]|rtf|txt|csv|pdf)$/i.test(name)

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

/** `root` is a shared item's id; null is one's own folder. */
export const query = (root: string | null, path: string) => `${root ? `root=${root}&` : ''}path=${encodeURIComponent(path)}`
export const contentUrl = (root: string | null, path: string) => `/api/content?${query(root, path)}`
export const join = (dir: string, name: string) => (dir ? `${dir}/${name}` : name)
export const hashFor = (root: string | null, path: string) =>
  `#/${root ? `s/${root}` : 'files'}/${path.split('/').map(encodeURIComponent).join('/')}`
