import { useVirtualizer } from '@tanstack/react-virtual'
import { ArrowDown, ArrowUp, Download, Eye, FileSpreadsheet, FileText, FolderInput, FolderOpen, FolderPlus, FolderUp, Info, Lock, LockKeyhole, LockKeyholeOpen, Pencil, Plus, Presentation, Share2, Star, StarOff, Tag, Trash2, Upload, X } from 'lucide-react'
import { useCallback, useEffect, useRef, useState, type ComponentProps } from 'react'
import { api, contentUrl, day, errorText, fail, features, fileKind, hashFor, opensInEditor, isOffice, join, query, size, when, type Listing, type Node, type Version } from './api'
import { endDrag, fromComputer, MOVED, startDrag, useDrop } from './dnd'
import { FileMark } from './FileMark'
import { glimpse } from './Glimpse'
import { FOLDERS_CHANGED } from './FolderTree'
import { Activity } from './History'
import { FolderPicker } from './Picker'
import { Sharing } from './Sharing'
import { Chips, TagPicker, TAGGED } from './tags'
import { ask, Dialog, Empty, Menu, tell, type MenuItem } from './ui'
import { Viewer, type Seen } from './Viewer'
import { addUploads, dropped, picked, useUploaded } from './uploads'

type Sort = { by: 'name' | 'modified' | 'size'; up: boolean }
/** Folders stay first; names compare the way people read numbers. */
function sorted(nodes: Node[], { by, up }: Sort) {
  const name = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' })
  return [...nodes].sort((a, b) => {
    if (a.is_dir !== b.is_dir) return a.is_dir ? -1 : 1
    const order = by === 'name' ? 0 : a[by] - b[by]
    return (order || name.compare(a.name, b.name)) * (up ? 1 : -1)
  })
}

/** Moves things to the trash. Undo is offered for one's own files, where restoring is always allowed. */
export async function remove(root: string | null, nodes: Node[], reload: () => void) {
  const trashed: string[] = []
  const failed: string[] = []
  for (const n of nodes) {
    try {
      trashed.push((await api<{ id: string }>('/trash', { root, path: n.path })).id)
    } catch (e) {
      failed.push(`${n.name}: ${errorText(e)}`)
    }
  }
  reload()
  if (failed.length) tell(failed.join(' '), { bad: true })
  if (!trashed.length) return
  const what = trashed.length === 1 && !failed.length ? `“${nodes[0]!.name}”` : `${trashed.length} items`
  const undo = async () => {
    for (const id of trashed) await api(`/trash/${id}/restore`, {}).catch(fail)
    reload()
  }
  tell(`Moved ${what} to the trash.`, { undo: root ? undefined : undo })
}

export function Files({ root, dir, title }: { root: string | null; dir: string; title: string }) {
  const [listing, setListing] = useState<Listing | null>(null)
  const [error, setError] = useState('')
  const [open, setOpen] = useState<Seen | null>(null)
  const [dragging, setDragging] = useState(false)
  const [filter, setFilter] = useState('')
  const [sort, setSort] = useState<Sort>({ by: 'name', up: true })
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set())
  const [panel, setPanel] = useState<{ view: 'details' | 'share'; node: Node } | null>(null)
  const [moving, setMoving] = useState<Node[] | null>(null)
  const [tagging, setTagging] = useState<Node[] | null>(null)
  const [moveError, setMoveError] = useState('')
  const picker = useRef<HTMLInputElement>(null)
  const folderPicker = useRef<HTMLInputElement>(null)
  const scroller = useRef<HTMLDivElement>(null)
  const place = `${root}:${dir}`
  const current = useRef(place)
  current.current = place

  const load = useCallback(() => {
    api<Listing>(`/files?${query(root, dir)}`).then(
      (l) => {
        if (current.current !== `${root}:${dir}`) return
        setListing(l)
        setError('')
      },
      (e) => {
        if (current.current === `${root}:${dir}`) setError(errorText(e))
      },
    )
  }, [root, dir])

  useEffect(() => {
    setListing(null)
    setFilter('')
    setChosen(new Set())
    load()
    // changes made on the server or on another device; unchanged answers cost only a header
    const timer = setInterval(() => document.visibilityState === 'visible' && load(), 5000)
    return () => clearInterval(timer)
  }, [load])
  useUploaded(load)
  useEffect(() => {
    const on = () => (setChosen(new Set()), load())
    addEventListener(MOVED, on)
    addEventListener(TAGGED, load)
    return () => (removeEventListener(MOVED, on), removeEventListener(TAGGED, load))
  }, [load])
  const folders = listing?.entries.filter((n) => n.is_dir).map((n) => n.path).join('\n')
  useEffect(() => {
    if (folders !== undefined && !root) dispatchEvent(new Event(FOLDERS_CHANGED))
  }, [folders, root])

  const nodes = sorted(
    (listing?.entries ?? []).filter((n) => !filter || n.name.toLowerCase().includes(filter.toLowerCase())),
    sort,
  )
  // only what is on screen can be acted on
  const selected = nodes.filter((n) => chosen.has(n.id))
  const rows = useVirtualizer({ count: nodes.length, getScrollElement: () => scroller.current, estimateSize: () => 52, overscan: 10 })
  const can = (p: 'write' | 'manage' | 'download' | 'share') => listing?.perms.includes(p) ?? false
  const preview = (n: Node) => setOpen({ ...n, root, download: can('download') })
  // a document's thumbnail is for the list only: there is no viewing it here
  const viewable = (n: Node) => !n.is_dir && ((n.thumb && !isOffice(n.name)) || (can('download') && !!fileKind(n.name)))

  async function newFolder() {
    const name = (await ask('New folder', { label: 'Folder name', action: 'Create' }))?.trim()
    if (name) api('/folders', { root, path: join(dir, name) }).then(load, fail)
  }

  async function newDocument(kind: string, what: string) {
    const name = (await ask(`New ${what}`, { label: 'Name', action: 'Create' }))?.trim()
    if (name) api<{ id: string }>('/office/new', { root, path: dir, name, kind }).then((r) => (location.hash = `#/edit/${r.id}`), fail)
  }

  async function rename(n: Node) {
    const name = (await ask('Rename', { value: n.name, label: 'New name', action: 'Rename', stem: !n.is_dir }))?.trim()
    if (!name || name === n.name) return
    if (name.includes('/')) return tell("A name can't contain /.", { bad: true })
    // a move can wait behind a big scan of the data folder: say so rather than seem to ignore it
    let done: (() => void) | undefined
    const slow = setTimeout(() => (done = tell(`Renaming “${n.name}”…`)), 1000)
    api('/move', { root, from: n.path, to: join(dir, name) })
      .then(load, fail)
      .finally(() => (clearTimeout(slow), done?.()))
  }

  async function move(to_root: string | null, folder: string) {
    const failed: string[] = []
    for (const n of moving!) await api('/move', { root, from: n.path, to_root, to_home: !to_root, to: join(folder, n.name) }).catch((e) => failed.push(`${n.name}: ${errorText(e)}`))
    load()
    if (failed.length === moving!.length) return setMoveError(failed.join(' '))
    tell(failed.length ? `Not everything moved. ${failed.join(' ')}` : `Moved ${moving!.length === 1 ? `“${moving![0]!.name}”` : `${moving!.length} items`}.`, { bad: failed.length > 0 })
    setMoving(null)
    setChosen(new Set())
  }

  // neither moved nor deleted: locked itself, or inside a locked folder
  const held = (n: Node) => !!n.locked || !!listing?.locked
  async function setLock(n: Node, locked: boolean, view_only = false) {
    const said = !locked ? 'is unlocked.' : view_only ? "is view only: it can't be changed, moved or deleted." : "is locked: it can't be deleted, moved or renamed."
    await api(`/nodes/${n.id}/lock`, { locked, view_only }).then(() => (load(), dispatchEvent(new Event(MOVED)), tell(`“${n.name}” ${said}`)), fail)
  }
  const locks = (n: Node): MenuItem[] => [
    !n.locked && { label: 'Lock', icon: LockKeyhole, onSelect: () => void setLock(n, true) },
    !n.view_only && { label: 'Lock as view only', icon: Eye, onSelect: () => void setLock(n, true, true) },
    !!n.view_only && { label: 'Allow editing, keep locked', icon: LockKeyhole, onSelect: () => void setLock(n, true) },
    !!n.locked && { label: 'Unlock', icon: LockKeyholeOpen, onSelect: () => void setLock(n, false) },
  ]

  // it stays where it is, unshared: its own page is the way in
  const isPrivate = (n: Node) => !root && n.is_dir && n.path === 'Private.encrypted'
  const actions = (n: Node): MenuItem[] => isPrivate(n) ? [{ label: 'Open', icon: Lock, href: '#/private' }] : [
    viewable(n) && !opensInEditor(n.name, can('download')) && { label: 'Open', icon: Eye, onSelect: () => preview(n) },
    can('download') && { label: n.is_dir ? 'Download as zip' : 'Download', icon: Download, href: contentUrl(root, n.path), download: true },
    can('share') && { label: 'Share', icon: Share2, onSelect: () => setPanel({ view: 'share', node: n }) },
    { label: n.favourite ? 'Remove favourite' : 'Add to favourites', icon: n.favourite ? StarOff : Star, onSelect: () => void api(`/nodes/${n.id}/mark`, { favourite: !n.favourite }).then(load, fail) },
    { label: 'Tags', icon: Tag, onSelect: () => setTagging([n]) },
    { label: 'Details', icon: Info, onSelect: () => setPanel({ view: 'details', node: n }) },
    ...(listing?.may_lock ? locks(n) : []),
    can('manage') && !held(n) && { label: 'Rename', icon: Pencil, onSelect: () => void rename(n) },
    can('manage') && !held(n) && { label: 'Move', icon: FolderInput, onSelect: () => (setMoveError(''), setMoving([n])) },
    can('manage') && !held(n) && { label: 'Delete', icon: Trash2, danger: true, onSelect: () => void remove(root, [n], load) },
  ]

  const create: MenuItem[] = [
    { label: 'Folder', icon: FolderPlus, onSelect: () => void newFolder() },
    features.office && { label: 'Document', icon: FileText, onSelect: () => void newDocument('docx', 'document') },
    features.office && { label: 'Spreadsheet', icon: FileSpreadsheet, onSelect: () => void newDocument('xlsx', 'spreadsheet') },
    features.office && { label: 'Presentation', icon: Presentation, onSelect: () => void newDocument('pptx', 'presentation') },
    { label: 'Upload a folder', icon: FolderUp, onSelect: () => folderPicker.current?.click() },
  ]

  // a right-click on one of several selected rows is about all of them
  const forSelected: MenuItem[] = [
    { label: `Tags for ${selected.length} items`, icon: Tag, onSelect: () => setTagging(selected) },
    can('manage') && { label: `Move ${selected.length} items`, icon: FolderInput, onSelect: () => (setMoveError(''), setMoving(selected)) },
    can('manage') && { label: `Delete ${selected.length} items`, icon: Trash2, danger: true, onSelect: () => (setChosen(new Set()), void remove(root, selected, load)) },
  ]
  // and on the space around the rows, about the folder
  const forFolder: MenuItem[] = [{ label: 'Upload files', icon: Upload, onSelect: () => picker.current?.click() }, ...create.map((i) => i && (i.label === 'Folder' ? { ...i, label: 'New folder' } : i.label === 'Upload a folder' ? i : { ...i, label: `New ${i.label.toLowerCase()}` }))]

  const column = (by: Sort['by'], label: string, className: string) => (
    <button
      className={`flex cursor-pointer items-center gap-1 hover:text-ink ${sort.by === by ? 'text-ink' : ''} ${className}`}
      aria-label={`Sort by ${label.toLowerCase()}`}
      // names start at A, dates and sizes at the newest and largest
      onClick={() => setSort(sort.by === by ? { by, up: !sort.up } : { by, up: by === 'name' })}
    >
      {label}
      {sort.by === by && (sort.up ? <ArrowUp size={13} /> : <ArrowDown size={13} />)}
    </button>
  )
  const toggle = (id: string) => {
    const next = new Set(chosen)
    if (!next.delete(id)) next.add(id)
    setChosen(next)
  }

  const parts = dir ? dir.split('/') : []
  // where this folder sits, ending in its own name as the title
  const crumbs = [{ name: title, href: hashFor(root, '') }, ...parts.map((p, i) => ({ name: p, href: hashFor(root, parts.slice(0, i + 1).join('/')) }))]
  return (
    <section
      className={`sheet flex min-h-0 flex-1 flex-col ${dragging ? '!border-accent ring-2 ring-accent' : ''}`}
      onDragOver={(e) => {
        if (!can('manage') || !fromComputer(e)) return
        e.preventDefault()
        setDragging(true)
      }}
      onDragLeave={(e) => !e.currentTarget.contains(e.relatedTarget as globalThis.Node | null) && setDragging(false)}
      // a folder inside takes its own drops
      onDropCapture={() => setDragging(false)}
      onDrop={(e) => {
        e.preventDefault()
        if (can('manage') && fromComputer(e)) dropped(e.dataTransfer).then((files) => addUploads(files, root, dir), fail)
      }}
    >
      <header className="flex min-h-14 flex-wrap items-center gap-2 border-b border-line px-4 py-2">
        <nav className="flex min-w-0 flex-1 basis-full flex-wrap items-baseline gap-x-1.5 sm:basis-48" aria-label="Folder">
          {crumbs.slice(0, -1).map((c, i) => (
            <Crumb key={c.href} root={root} path={parts.slice(0, i).join('/')} name={c.name} href={c.href} enabled={can('manage')} />
          ))}
          <h1 className="min-w-0 truncate text-xl font-semibold">
            <a href={crumbs.at(-1)!.href}>{crumbs.at(-1)!.name}</a>
          </h1>
        </nav>
        <input className="field !w-auto min-w-0 flex-1 !py-1.5 !text-sm sm:!w-44 sm:flex-none" type="search" placeholder="Filter this folder" aria-label="Filter by name" value={filter} onChange={(e) => setFilter(e.target.value)} />
        {can('manage') && (
          <>
            <Menu label="New" className="btn" items={create}>
              <Plus size={16} /> New
            </Menu>
            <button className="btn-primary" onClick={() => picker.current?.click()}>
              <Upload size={16} /> Upload
            </button>
          </>
        )}
        {[picker, folderPicker].map((ref, i) => (
          <input
            key={i}
            ref={ref}
            type="file"
            multiple
            hidden
            {...(i === 1 ? { webkitdirectory: '' } : {})}
            onChange={(e) => {
              addUploads(picked(e.target.files ?? []), root, dir)
              e.target.value = ''
            }}
          />
        ))}
      </header>

      {selected.length > 0 ? (
        <div className="flex min-h-10 items-center gap-2 border-b border-line bg-accent-soft px-3 text-sm" role="toolbar" aria-label="Selected items">
          <button className="btn-icon !size-8" aria-label="Clear selection" onClick={() => setChosen(new Set())}>
            <X size={16} />
          </button>
          <span className="flex-1 font-medium">{selected.length} selected</span>
          <button className="btn !py-1" onClick={() => setTagging(selected)}>
            <Tag size={15} /> Tags
          </button>
          {can('manage') && (
            <>
              <button className="btn !py-1" onClick={() => (setMoveError(''), setMoving(selected))}>
                <FolderInput size={15} /> Move
              </button>
              <button className="btn !py-1 text-danger" onClick={() => (setChosen(new Set()), void remove(root, selected, load))}>
                <Trash2 size={15} /> Delete
              </button>
            </>
          )}
        </div>
      ) : (
        <div className="flex min-h-10 items-center gap-3 border-b border-line px-3 text-xs font-medium text-muted">
          <input type="checkbox" className="size-4" aria-label="Select all" checked={false} disabled={!nodes.length} onChange={() => setChosen(new Set(nodes.filter((n) => !(!root && n.is_dir && n.path === 'Private.encrypted')).map((n) => n.id)))} />
          {column('name', 'Name', 'flex-1 pl-11')}
          {column('modified', 'Modified', 'hidden w-32 sm:flex')}
          {column('size', 'Size', 'w-16 justify-end')}
          <span className="w-9" />
        </div>
      )}

      {error && (
        <p className="p-4 text-sm text-danger" role="alert">
          {error}
        </p>
      )}
      <div ref={scroller} className="min-h-0 flex-1 overflow-auto" data-context={can('manage') || undefined}>
        {can('manage') && <Menu label="In this folder" className="hidden" items={forFolder} />}
        {!listing && !error && <p className="p-4 text-muted">Loading…</p>}
        {listing && nodes.length === 0 && (
          <Empty icon={FolderOpen} title={filter ? 'No names match.' : 'Nothing here yet.'}>
            {filter ? 'The search box at the top also looks inside files and other folders.' : can('manage') ? 'Drop files here, or use Upload. New makes a folder.' : null}
          </Empty>
        )}
        <div style={{ height: rows.getTotalSize(), position: 'relative' }}>
          {rows.getVirtualItems().map((v) => {
            const n = nodes[v.index]
            if (!n) return null
            const name = `min-w-0 truncate text-left hover:underline ${n.is_dir ? 'font-medium' : ''}`
            const movable = can('manage') && !isPrivate(n)
            return (
              <Row
                key={n.id}
                root={root}
                node={n}
                target={movable && n.is_dir}
                {...(isPrivate(n) ? {} : glimpse({ ...n, root, download: can('download') }))}
                className={`absolute inset-x-0 flex items-center gap-3 border-b border-line/60 px-3 ${chosen.has(n.id) ? 'bg-accent-soft' : 'hover:bg-paper-2'}`}
                style={{ top: v.start, height: v.size }}
                draggable={movable}
                data-context
                // a selected row brings the rest of the selection along
                onDragStart={(e) => startDrag(e, root, chosen.has(n.id) ? selected : [n])}
                onDragEnd={endDrag}
              >
                <input type="checkbox" className={`size-4 shrink-0 ${isPrivate(n) ? 'invisible' : ''}`} aria-label={`Select ${n.name}`} checked={chosen.has(n.id)} onChange={() => toggle(n.id)} />
                <FileMark name={n.name} folder={n.is_dir} thumb={n.thumb ? n : null} />
                <span className="flex min-w-0 flex-1 items-center gap-2">
                  {isPrivate(n) ? (
                    <a className={`${name} flex items-center gap-1.5`} href="#/private">
                      Private folder <Lock size={13} className="text-muted" />
                    </a>
                  ) : n.is_dir ? (
                    <a draggable={!movable} className={name} href={hashFor(root, n.path)}>
                      {n.name}
                    </a>
                  ) : opensInEditor(n.name, can('download')) ? (
                    <a draggable={!movable} className={name} href={`#/edit/${n.id}`}>
                      {n.name}
                    </a>
                  ) : viewable(n) ? (
                    <button className={`${name} cursor-pointer`} onClick={() => preview(n)}>
                      {n.name}
                    </button>
                  ) : can('download') ? (
                    <a draggable={!movable} className={name} href={contentUrl(root, n.path)} download>
                      {n.name}
                    </a>
                  ) : (
                    <span className="min-w-0 truncate">{n.name}</span>
                  )}
                  {held(n) && <LockKeyhole size={13} className="shrink-0 text-muted" aria-label="Locked" />}
                  {n.view_only && <Eye size={13} className="shrink-0 text-muted" aria-label="View only" />}
                  {n.favourite && <Star size={13} className="shrink-0 fill-current text-[#d99a1e]" aria-label="Favourite" />}
                  <Chips names={n.tags ?? []} />
                </span>
                <span className="hidden w-32 shrink-0 text-sm text-muted sm:block" title={when(n.modified)}>
                  {day(n.modified)}
                </span>
                <span className="w-16 shrink-0 text-right text-sm text-muted tabular-nums">{n.is_dir ? '' : size(n.size)}</span>
                {can('share') && !isPrivate(n) && (
                  <button className="btn-icon" aria-label={`Share ${n.name}`} title="Share or make a public link" onClick={() => setPanel({ view: 'share', node: n })}>
                    <Share2 size={16} />
                  </button>
                )}
                <Menu label={`Actions for ${n.name}`} items={actions(n)} context={selected.length > 1 && chosen.has(n.id) ? forSelected : undefined} />
              </Row>
            )
          })}
        </div>
      </div>

      {open && <Viewer file={open} around={nodes.filter((n) => !n.is_dir && ((n.thumb && !isOffice(n.name)) || fileKind(n.name))).map((n) => ({ ...n, root, download: can('download') }))} onClose={() => setOpen(null)} />}
      {panel?.view === 'share' && <Sharing node={panel.node} onClose={() => setPanel(null)} />}
      {panel?.view === 'details' && <Details key={panel.node.id} node={panel.node} tags={listing?.entries.find((e) => e.id === panel.node.id)?.tags ?? panel.node.tags ?? []} onTags={() => (setPanel(null), setTagging([listing?.entries.find((e) => e.id === panel.node.id) ?? panel.node]))} can={can} onClose={() => setPanel(null)} onChanged={load} />}
      {tagging && <TagPicker nodes={tagging} onClose={() => setTagging(null)} />}
      {moving && (
        <FolderPicker
          title={`Move ${moving.length === 1 ? `“${moving[0]!.name}”` : `${moving.length} items`} to`}
          onClose={() => setMoving(null)}
          onPick={(to_root, folder) => void move(to_root, folder)}
          error={moveError}
        />
      )}
    </section>
  )
}

/** A line of the list. A folder's line is also a place to drop on. */
function Row({ root, node, target, className, children, ...rest }: { root: string | null; node: Node; target: boolean } & ComponentProps<'div'>) {
  const { over, handlers } = useDrop(root, node.path, `“${node.name}”`, target)
  return (
    <div {...rest} {...handlers} className={`${className} ${over ? '!bg-accent-soft ring-2 ring-accent ring-inset' : ''}`}>
      {children}
    </div>
  )
}

/** A folder on the way to this one, also a place to drop on. */
function Crumb({ root, path, name, href, enabled }: { root: string | null; path: string; name: string; href: string; enabled: boolean }) {
  const { over, handlers } = useDrop(root, path, `“${name}”`, enabled)
  return (
    <span className="flex min-w-0 items-baseline gap-1.5 text-muted">
      <a className={`max-w-40 truncate rounded hover:text-ink hover:underline ${over ? 'bg-accent-soft ring-2 ring-accent' : ''}`} href={href} {...handlers}>
        {name}
      </a>
      /
    </span>
  )
}

/** Beside the files: tags, earlier versions and what happened. */
function Details({ node, tags, onTags, can, onClose, onChanged }: { node: Node; tags: string[]; onTags: () => void; can: (p: 'write' | 'manage' | 'download' | 'share') => boolean; onClose: () => void; onChanged: () => void }) {
  const [versions, setVersions] = useState<Version[] | null>(null)

  const load = useCallback(() => {
    if (!node.is_dir) api<Version[]>(`/versions/${node.id}`).then(setVersions, fail)
  }, [node])
  useEffect(load, [load])

  return (
    <Dialog side title={node.name} onClose={onClose}>
      <div className="mb-4 flex items-center gap-4">
        <FileMark name={node.name} folder={node.is_dir} thumb={node.thumb ? node : null} large />
        <dl className="grid grid-cols-[auto_1fr] gap-x-3 text-sm">
          {!node.is_dir && (
            <>
              <dt className="text-muted">Size</dt>
              <dd>{size(node.size)}</dd>
            </>
          )}
          <dt className="text-muted">Modified</dt>
          <dd>{when(node.modified)}</dd>
        </dl>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <Chips names={tags} full />
        <button className="btn" onClick={onTags}>
          <Tag size={15} /> Edit tags
        </button>
      </div>
      {!node.is_dir && (
        <>
          <h3 className="mt-5 mb-1 font-semibold">Earlier versions</h3>
          {versions?.length === 0 && <p className="text-sm text-muted">None yet. One is kept each time the file changes.</p>}
          <ul className="text-sm">
            {versions?.map((v) => (
              <li key={v.id} className="flex items-center gap-2 border-b border-line py-1.5">
                <span className="flex-1">
                  {when(v.created)}
                  <span className="block text-muted">{size(v.size)}</span>
                </span>
                {can('download') && (
                  <a className="btn" href={`/api/versions/${node.id}/${v.id}/content`} download>
                    Download
                  </a>
                )}
                {can('write') && (
                  <button className="btn" onClick={() => api(`/versions/${node.id}/${v.id}/restore`, {}).then(() => (tell('Version restored.'), load(), onChanged()), fail)}>
                    Restore
                  </button>
                )}
              </li>
            ))}
          </ul>
        </>
      )}
      <Activity node={node.id} />
    </Dialog>
  )
}
