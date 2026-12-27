import { useEffect, useState } from 'react'
import { api, contentUrl, errorText, features, hashFor, isDocument, when } from './api'

type Item = { kind: string; actor: string; node: string; name: string; is_dir: boolean; root: string | null; path: string; at: number; unread: boolean; trashed?: boolean }
export type Notifications = { unread: number; items: Item[] }

const text: Record<string, (i: Item) => string> = {
  shared: (i) => `shared “${i.name}” with you`,
  mention: (i) => `mentioned you in “${i.name}”`,
  changed: (i) => `${i.trashed ? 'deleted' : 'changed'} your ${i.is_dir ? 'folder' : 'file'} “${i.name}”`,
}

const link = (i: Item) => (i.trashed ? '#/trash' : i.is_dir ? hashFor(i.root, i.path) : features.office && isDocument(i.name) ? `#/edit/${i.node}` : contentUrl(i.root, i.path))

export function Inbox({ onRead }: { onRead: () => void }) {
  const [data, setData] = useState<Notifications | null>(null)
  const [error, setError] = useState('')
  useEffect(() => {
    api<Notifications>('/notifications').then(
      (d) => {
        setData(d)
        if (d.unread) api('/notifications/read', {}).then(onRead, () => {})
      },
      (e) => setError(errorText(e)),
    )
  }, [onRead])
  return (
    <div className="min-h-0 flex-1 overflow-auto rounded-xl border border-line bg-paper shadow">
      <h1 className="border-b border-line p-3 font-semibold">Notifications</h1>
      {error && <p className="p-3 text-sm text-red-600">{error}</p>}
      {data?.items.length === 0 && <p className="p-8 text-center text-muted">Nothing yet.</p>}
      <ul>
        {data?.items.map((i, n) => (
          <li key={n} className={`border-b border-line px-3 py-2 ${i.unread ? 'bg-paper-2 font-medium' : ''}`}>
            <a className="hover:underline" href={link(i)}>
              {i.actor} {(text[i.kind] ?? (() => i.kind))(i)}
            </a>
            <span className="block text-sm font-normal text-muted">{when(i.at)}</span>
          </li>
        ))}
      </ul>
    </div>
  )
}
