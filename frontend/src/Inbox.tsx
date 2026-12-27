import { useEffect, useState } from 'react'
import { Bell } from 'lucide-react'
import { api, contentUrl, day, errorText, features, hashFor, isDocument } from './api'
import { Empty, Page } from './ui'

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
    <Page title="Notifications">
      {error && <p className="p-4 text-sm text-danger">{error}</p>}
      {data?.items.length === 0 && (
        <Empty icon={Bell} title="Nothing yet.">
          You’ll hear here when something is shared with you, someone mentions you, or your files are changed by others.
        </Empty>
      )}
      <ul>
        {data?.items.map((i, n) => (
          <li key={n} className={`border-b border-line px-4 py-2 ${i.unread ? 'bg-accent-soft font-medium' : ''}`}>
            <a className="hover:underline" href={link(i)}>
              {i.actor} {(text[i.kind] ?? (() => i.kind))(i)}
            </a>
            <span className="block text-sm font-normal text-muted">{day(i.at)}</span>
          </li>
        ))}
      </ul>
    </Page>
  )
}
