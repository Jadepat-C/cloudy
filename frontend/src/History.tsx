import { useEffect, useState } from 'react'
import { api, errorText, when } from './api'

type Entry = { actor: string; action: string; detail: string; name: string; at: number }

const words: Record<string, (e: Entry) => string> = {
  added: () => 'added',
  updated: () => 'changed',
  edited: () => 'edited',
  renamed: (e) => `renamed from “${e.detail}” to`,
  moved: () => 'moved',
  deleted: () => 'deleted',
  restored: () => 'restored',
  restored_version: () => 'restored an earlier version of',
  shared: (e) => `shared with ${e.detail}:`,
  link_created: () => 'made a public link to',
}

export function Activity({ node }: { node: string }) {
  const [entries, setEntries] = useState<Entry[] | null>(null)
  const [error, setError] = useState('')
  useEffect(() => void api<Entry[]>(`/activity/${node}`).then(setEntries, (e) => setError(errorText(e))), [node])
  return (
    <>
      <h3 className="mt-4 mb-1 font-medium">Activity</h3>
      {error && <p className="text-sm text-red-600">{error}</p>}
      {entries?.length === 0 && <p className="text-sm text-muted">Nothing recorded yet.</p>}
      <ul className="max-h-48 overflow-auto text-sm">
        {entries?.map((e, i) => (
          <li key={i} className="border-b border-line py-1.5 break-words">
            <span className="font-medium">{e.actor === 'server' ? 'On the server, someone' : e.actor}</span> {(words[e.action] ?? (() => e.action))(e)} {e.name}
            <span className="block text-muted">{when(e.at)}</span>
          </li>
        ))}
      </ul>
    </>
  )
}
