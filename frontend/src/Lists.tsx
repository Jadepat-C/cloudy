import { useCallback, useEffect, useRef, useState } from 'react'
import { api, contentUrl, day, fail, fileKind, hashFor, opensInEditor, size, type Shared } from './api'
import { Clock, Download, FolderOpen, Share2, Star, Tag, Users, X } from 'lucide-react'
import { MOVED } from './dnd'
import { TAGGED } from './tags'
import { useUploaded } from './uploads'
import { FileMark } from './FileMark'
import { glimpse } from './Glimpse'
import { Empty, Menu, Page, type MenuItem } from './ui'
import { Viewer, type Seen } from './Viewer'
import { Sharing } from './Sharing'

/** "Shared with me", favourites and tagged items: entries from all over, each with its own root. */
export function Items({ title, url, empty, tag }: { title: string; url: string; empty: string; tag?: string }) {
  const [items, setItems] = useState<Shared[] | null>(null)
  const [open, setOpen] = useState<Seen | null>(null)
  const [sharing, setSharing] = useState<Shared | null>(null)
  // one component serves all these pages: a late answer for the page before must not land here
  const current = useRef(url)
  current.current = url
  const load = useCallback(() => void api<Shared[]>(url).then((l) => current.current === url && setItems(l), fail), [url])
  useEffect(() => {
    setItems(null)
    load()
    addEventListener(MOVED, load)
    addEventListener(TAGGED, load)
    // what changes elsewhere: another device, or the server itself
    const timer = setInterval(() => document.visibilityState === 'visible' && load(), 30000)
    return () => {
      removeEventListener(MOVED, load)
      removeEventListener(TAGGED, load)
      clearInterval(timer)
    }
  }, [load])
  useUploaded(load)
  const untag = (n: Shared) => void api('/tags/apply', { nodes: [n.id], remove: [tag] }).then(() => dispatchEvent(new Event(TAGGED)), fail)
  const actions = (n: Shared): MenuItem[] => [
    // a shared item itself has no folder here to be shown in
    n.is_dir
      ? { label: 'Open', icon: FolderOpen, href: hashFor(n.root, n.path) }
      : !!n.path && { label: 'Show in folder', icon: FolderOpen, href: hashFor(n.root, n.path.split('/').slice(0, -1).join('/')) },
    n.perms.includes('download') && { label: n.is_dir ? 'Download as zip' : 'Download', icon: Download, href: contentUrl(n.root, n.path), download: true },
    n.perms.includes('share') && { label: 'Share', icon: Share2, onSelect: () => setSharing(n) },
    !!tag && { label: 'Remove this tag', icon: X, onSelect: () => untag(n) },
  ]
  return (
    <Page title={title}>
      {items?.length === 0 && (
        <Empty icon={url === '/shared' ? Users : url === '/marked' ? Star : url === '/recent' ? Clock : Tag} title={empty}>
          {url === '/shared' ? 'Files and folders that others share with you appear here.' : url === '/marked' ? 'Add one from the ⋮ menu of any file.' : url === '/recent' ? 'Files you add or change appear here.' : null}
        </Empty>
      )}
      <ul>
        {items?.map((n) => (
          <li key={n.id} data-context className="flex items-center gap-3 border-b border-line px-4 py-2 hover:bg-paper-2" {...glimpse({ ...n, download: n.perms.includes('download'), thumb: n.thumb ?? ['image', 'raw', 'video', 'pdf'].includes(fileKind(n.name) ?? '') })}>
            <Menu label={`Actions for ${n.name}`} className="hidden" items={actions(n)} />
            <FileMark name={n.name} folder={n.is_dir} />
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
            {n.changed && (
              <span className="hidden max-w-48 truncate text-sm text-muted sm:inline" title={n.path}>
                {n.path.split('/').slice(0, -1).join(' / ')}
              </span>
            )}
            {n.changed && <span className="shrink-0 text-sm text-muted">{day(n.changed)}</span>}
            <span className="w-16 text-right text-sm text-muted">{n.is_dir ? '' : size(n.size)}</span>
            {n.perms.includes('share') && (
              <button className="btn-icon" aria-label={`Share ${n.name}`} title="Share or make a public link" onClick={() => setSharing(n)}>
                <Share2 size={16} />
              </button>
            )}
            {tag && (
              <button className="btn-icon" aria-label={`Remove the tag from ${n.name}`} title="Remove this tag" onClick={() => untag(n)}>
                <X size={16} />
              </button>
            )}
          </li>
        ))}
      </ul>
      {open && <Viewer file={open} onClose={() => setOpen(null)} />}
      {sharing && <Sharing node={sharing} onClose={() => setSharing(null)} />}
    </Page>
  )
}
