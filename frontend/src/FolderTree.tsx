import { ChevronRight, Eye, Folder, FolderOpen, FolderPlus, LockKeyhole, LockKeyholeOpen, Pencil, Trash2 } from 'lucide-react'
import { useCallback, useEffect, useState } from 'react'
import { api, fail, hashFor, join, query, type Listing, type Node } from './api'
import { endDrag, MOVED, startDrag, useDrop } from './dnd'
import { remove } from './Files'
import { ask, Menu, tell } from './ui'
import { useUploaded } from './uploads'

/** Sent when the folders on screen changed, so the tree reads them again. */
export const FOLDERS_CHANGED = 'cloudy:folders'

const names = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' })
// outside the component: what was open stays open after a trip to the editor
const remembered = new Set<string>()

/** The person's own folders. `current` is the folder being shown, null when another page is. */
export function FolderTree({ current }: { current: string | null }) {
  const [open, setOpen] = useState<ReadonlySet<string>>(remembered)
  const change = useCallback((paths: string[], on: boolean) => {
    for (const p of paths) on ? remembered.add(p) : remembered.delete(p)
    setOpen(new Set(remembered))
  }, [])
  // an uploaded folder should show at once, not at the next round
  useUploaded(useCallback(() => void dispatchEvent(new Event(FOLDERS_CHANGED)), []))
  // the way down to where one is
  useEffect(() => {
    const parts = current?.split('/') ?? []
    if (parts.length > 1) change(parts.slice(0, -1).map((_, i) => parts.slice(0, i + 1).join('/')), true)
  }, [current, change])
  return <Branch dir="" depth={0} current={current} open={open} change={change} />
}

type Props = { dir: string; depth: number; current: string | null; open: ReadonlySet<string>; change: (paths: string[], on: boolean) => void }

function Branch({ dir, depth, current, open, change }: Props) {
  const [folders, setFolders] = useState<Node[] | null>(null)
  // this folder is, or is inside, a locked one
  const [covered, setCovered] = useState(false)
  useEffect(() => {
    const load = () =>
      void api<Listing>(`/files?${query(null, dir)}`).then(
        // the private folder has its own place in the sidebar
        (l) => (setCovered(l.locked), setFolders(l.entries.filter((n) => n.is_dir && n.path !== 'Private.encrypted').sort((a, b) => names.compare(a.name, b.name)))),
        () => setFolders([]),
      )
    load()
    addEventListener(FOLDERS_CHANGED, load)
    addEventListener(MOVED, load)
    // for what changes elsewhere: another device, or the server itself
    const timer = setInterval(() => document.visibilityState === 'visible' && load(), 30000)
    return () => {
      removeEventListener(FOLDERS_CHANGED, load)
      removeEventListener(MOVED, load)
      clearInterval(timer)
    }
  }, [dir])

  if (!folders || (!depth && !folders.length)) return null
  if (!folders.length)
    return (
      <p className="py-1 text-xs text-muted" style={{ paddingLeft: depth * 12 + 16 }}>
        No folders inside
      </p>
    )
  return (
    <ul>
      {folders.map((f) => (
        <Row key={f.id} folder={f} covered={covered} depth={depth} current={current} open={open} change={change} />
      ))}
    </ul>
  )
}

function Row({ folder, covered, depth, current, open, change }: Omit<Props, 'dir'> & { folder: Node; covered: boolean }) {
  const held = covered || !!folder.locked
  const expanded = open.has(folder.path)
  const here = current === folder.path
  // resting on a closed folder opens it, to reach the ones inside
  const { over, handlers } = useDrop(null, folder.path, `“${folder.name}”`, true, () => change([folder.path], true))
  const again = () => void dispatchEvent(new Event(MOVED))
  async function newInside() {
    const name = (await ask(`New folder in “${folder.name}”`, { label: 'Folder name', action: 'Create' }))?.trim()
    if (name) api('/folders', { path: join(folder.path, name) }).then(() => (change([folder.path], true), again()), fail)
  }
  async function rename() {
    const name = (await ask('Rename', { value: folder.name, label: 'New name', action: 'Rename' }))?.trim()
    if (!name || name === folder.name) return
    if (name.includes('/')) return tell("A name can't contain /.", { bad: true })
    const to = join(folder.path.split('/').slice(0, -1).join('/'), name)
    api('/move', { from: folder.path, to }).then(() => {
      follow(hashFor(null, to))
      again()
    }, fail)
  }
  /** If the folder being looked at is this one or inside it, goes where it went. */
  const follow = (now: string) => {
    const was = hashFor(null, folder.path)
    if (location.hash === was || location.hash.startsWith(`${was}/`)) location.hash = now + location.hash.slice(was.length)
  }
  const trash = () => {
    const was = hashFor(null, folder.path)
    if (location.hash === was || location.hash.startsWith(`${was}/`)) location.hash = hashFor(null, folder.path.split('/').slice(0, -1).join('/'))
    void remove(null, [folder], again)
  }
  const setLock = (locked: boolean, view_only = false) => void api(`/nodes/${folder.id}/lock`, { locked, view_only }).then(again, fail)
  return (
    <li>
      <div
        className={`flex items-center rounded-md text-sm ${over ? 'bg-accent-soft ring-2 ring-accent ring-inset' : here ? 'bg-accent-soft' : 'hover:bg-paper/60'} ${here ? 'font-semibold' : ''}`}
        style={{ paddingLeft: depth * 12 }}
        draggable
        data-context
        onDragStart={(e) => startDrag(e, null, [folder])}
        onDragEnd={endDrag}
        {...handlers}
      >
        <button
          className="flex size-7 shrink-0 cursor-pointer items-center justify-center rounded text-muted hover:text-ink"
          aria-expanded={expanded}
          aria-label={`Folders in ${folder.name}`}
          onClick={() => change([folder.path], !expanded)}
        >
          <ChevronRight size={14} className={expanded ? 'rotate-90' : ''} />
        </button>
        <a draggable={false} href={hashFor(null, folder.path)} className="flex min-w-0 flex-1 items-center gap-2 py-1.5 pr-2" aria-current={here ? 'page' : undefined} title={folder.name}>
          <Folder size={15} className="shrink-0 text-muted" />
          <span className="truncate">{folder.name}</span>
          {held && <LockKeyhole size={12} className="shrink-0 text-muted" aria-label="Locked" />}
          {folder.view_only && <Eye size={12} className="shrink-0 text-muted" aria-label="View only" />}
        </a>
        <Menu
          label={`Actions for folder ${folder.name}`}
          className="hidden"
          items={[
            { label: 'Open', icon: FolderOpen, href: hashFor(null, folder.path) },
            !folder.view_only && { label: 'New folder inside', icon: FolderPlus, onSelect: () => void newInside() },
            !folder.locked && { label: 'Lock', icon: LockKeyhole, onSelect: () => setLock(true) },
            !folder.view_only && { label: 'Lock as view only', icon: Eye, onSelect: () => setLock(true, true) },
            !!folder.view_only && { label: 'Allow editing, keep locked', icon: LockKeyhole, onSelect: () => setLock(true) },
            !!folder.locked && { label: 'Unlock', icon: LockKeyholeOpen, onSelect: () => setLock(false) },
            !held && { label: 'Rename', icon: Pencil, onSelect: () => void rename() },
            !held && { label: 'Delete', icon: Trash2, danger: true, onSelect: trash },
          ]}
        />
      </div>
      {expanded && <Branch dir={folder.path} depth={depth + 1} current={current} open={open} change={change} />}
    </li>
  )
}
