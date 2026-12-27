import { useEffect, useState } from 'react'
import { api, contentUrl, fail, fileKind, hashFor, opensInEditor, size, type Shared } from './api'
import { Viewer, type Seen } from './Viewer'

/** "Shared with me", favourites and tagged items: entries from all over, each with its own root. */
export function Items({ title, url, empty }: { title: string; url: string; empty: string }) {
  const [items, setItems] = useState<Shared[] | null>(null)
  const [open, setOpen] = useState<Seen | null>(null)
  useEffect(() => {
    setItems(null)
    api<Shared[]>(url).then(setItems, fail)
  }, [url])
  return (
    <div className="min-h-0 flex-1 overflow-auto rounded-xl border border-line bg-paper shadow">
      <h2 className="border-b border-line p-3 font-semibold">{title}</h2>
      {items?.length === 0 && <p className="p-8 text-center text-muted">{empty}</p>}
      <ul>
        {items?.map((n) => (
          <li key={n.id} className="flex items-center gap-3 border-b border-line px-3 py-3">
            <span aria-hidden>{n.is_dir ? '📁' : '📄'}</span>
            {n.is_dir ? (
              <a className="min-w-0 flex-1 truncate font-medium" href={hashFor(n.root, n.path)}>
                {n.name}
              </a>
            ) : opensInEditor(n.name, n.perms.includes('download')) ? (
              <a className="min-w-0 flex-1 truncate" href={`#/edit/${n.id}`}>
                {n.name}
              </a>
            ) : fileKind(n.name) ? (
              // pictures, video and PDF have a server-made preview even for people who may only look
              <button className="min-w-0 flex-1 truncate text-left hover:underline" onClick={() => setOpen({ ...n, download: n.perms.includes('download'), thumb: ['image', 'raw', 'video', 'pdf'].includes(fileKind(n.name) ?? '') })}>
                {n.name}
              </button>
            ) : n.perms.includes('download') ? (
              <a className="min-w-0 flex-1 truncate" href={contentUrl(n.root, n.path)} download>
                {n.name}
              </a>
            ) : (
              <span className="min-w-0 flex-1 truncate">{n.name}</span>
            )}
            <span className="text-sm text-muted">{n.owner === null ? 'Team folder' : n.owner ? `from ${n.owner}` : ''}</span>
            <span className="w-16 text-right text-sm text-muted">{n.is_dir ? '' : size(n.size)}</span>
          </li>
        ))}
      </ul>
      {open && <Viewer file={open} onClose={() => setOpen(null)} />}
    </div>
  )
}
