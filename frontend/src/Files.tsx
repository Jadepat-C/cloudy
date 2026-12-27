import { useVirtualizer } from '@tanstack/react-virtual'
import { useCallback, useEffect, useRef, useState } from 'react'
import { api, contentUrl, errorText, fail, features, fileKind, hashFor, opensInEditor, join, query, size, thumbUrl, when, type Listing, type Node, type Version } from './api'
import { Activity } from './History'
import { FolderPicker } from './Picker'
import { Sharing } from './Sharing'
import { Dialog } from './ui'
import { Viewer, type Seen } from './Viewer'
import { dropped, picked, useUploads } from './uploads'

export function Files({ root, dir, title }: { root: string | null; dir: string; title: string }) {
  const [listing, setListing] = useState<Listing | null>(null)
  const [error, setError] = useState('')
  const [selected, setSelected] = useState<Node | null>(null)
  const [open, setOpen] = useState<Seen | null>(null)
  const [dragging, setDragging] = useState(false)
  const [filter, setFilter] = useState('')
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
    load()
    // changes made on the server or on another device; unchanged answers cost only a header
    const timer = setInterval(() => document.visibilityState === 'visible' && load(), 5000)
    return () => clearInterval(timer)
  }, [load])

  const uploads = useUploads(load)
  const nodes = (listing?.entries ?? []).filter((n) => !filter || n.name.toLowerCase().includes(filter.toLowerCase()))
  const rows = useVirtualizer({ count: nodes.length, getScrollElement: () => scroller.current, estimateSize: () => 48, overscan: 10 })
  const can = (p: 'write' | 'download' | 'share') => listing?.perms.includes(p) ?? false

  function newFolder() {
    const name = prompt('Folder name')?.trim()
    if (name) api('/folders', { root, path: join(dir, name) }).then(load, fail)
  }

  function newDocument(kind: string) {
    const name = prompt('Name')?.trim()
    if (name) api<{ id: string }>('/office/new', { root, path: dir, name, kind }).then((r) => (location.hash = `#/edit/${r.id}`), fail)
  }

  const parts = dir ? dir.split('/') : []
  return (
    <div
      className={`flex min-h-0 flex-1 flex-col rounded-xl border bg-paper shadow ${dragging ? 'border-accent ring-2 ring-accent' : 'border-line'}`}
      onDragOver={(e) => {
        if (!can('write') || !e.dataTransfer.types.includes('Files')) return
        e.preventDefault()
        setDragging(true)
      }}
      onDragLeave={(e) => !e.currentTarget.contains(e.relatedTarget as globalThis.Node | null) && setDragging(false)}
      onDrop={(e) => {
        e.preventDefault()
        setDragging(false)
        if (can('write')) dropped(e.dataTransfer).then((files) => uploads.add(files, root, dir), fail)
      }}
    >
      <div className="flex flex-wrap items-center gap-2 border-b border-line p-3">
        <nav className="flex min-w-0 flex-1 flex-wrap items-center gap-1">
          <a className="font-semibold hover:underline" href={hashFor(root, '')}>
            {title}
          </a>
          {parts.map((p, i) => (
            <span key={i} className="flex min-w-0 items-center gap-1">
              <span className="text-muted">/</span>
              <a className="truncate hover:underline" href={hashFor(root, parts.slice(0, i + 1).join('/'))}>
                {p}
              </a>
            </span>
          ))}
        </nav>
        <input className="field !w-36 !py-1 !text-sm" placeholder="Filter" aria-label="Filter by name" value={filter} onChange={(e) => setFilter(e.target.value)} />
        {can('write') && (
          <>
            {features.office && (
              <select className="btn" aria-label="New document" value="" onChange={(e) => newDocument(e.target.value)}>
                <option value="">New…</option>
                <option value="docx">Document</option>
                <option value="xlsx">Spreadsheet</option>
                <option value="pptx">Presentation</option>
              </select>
            )}
            <button className="btn" onClick={newFolder}>
              New folder
            </button>
            <button className="btn" onClick={() => folderPicker.current?.click()}>
              Upload folder
            </button>
            <button className="btn-primary" onClick={() => picker.current?.click()}>
              Upload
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
              uploads.add(picked(e.target.files ?? []), root, dir)
              e.target.value = ''
            }}
          />
        ))}
      </div>

      {uploads.items.length > 0 && (
        <ul className="max-h-40 overflow-auto border-b border-line bg-paper-2 px-3 py-2 text-sm">
          {uploads.items.slice(0, 50).map((u) => (
            <li key={u.key} className="flex items-center gap-2 py-1">
              <span className="min-w-0 flex-1 truncate">{u.name}</span>
              {u.error ? <span className="text-red-600">{u.error}</span> : <progress className="w-28" max={u.total} value={u.sent} />}
              <span className="w-24 text-right text-muted">{u.error ? '' : `${size(u.sent)} / ${size(u.total)}`}</span>
              {u.error && (
                <button className="btn" onClick={() => uploads.retry(u)}>
                  Retry
                </button>
              )}
              <button className="btn" onClick={() => uploads.cancel(u)}>
                Cancel
              </button>
            </li>
          ))}
          {uploads.items.length > 50 && <li className="py-1 text-muted">and {uploads.items.length - 50} more waiting</li>}
        </ul>
      )}

      {error && <p className="p-3 text-sm text-red-600">{error}</p>}
      <div ref={scroller} className="min-h-0 flex-1 overflow-auto">
        {listing && nodes.length === 0 && <p className="p-8 text-center text-muted">{filter ? 'No names match.' : 'Nothing here yet.'}</p>}
        <div style={{ height: rows.getTotalSize(), position: 'relative' }}>
          {rows.getVirtualItems().map((v) => {
            const n = nodes[v.index]
            if (!n) return null
            return (
              <div key={n.id} className="absolute inset-x-0 flex items-center gap-3 border-b border-line px-3 hover:bg-paper-2" style={{ top: v.start, height: v.size }}>
                {n.thumb ? (
                  <img className="h-8 w-8 rounded object-cover" src={thumbUrl(n)} alt="" loading="lazy" />
                ) : (
                  <span className="w-8 text-center" aria-hidden>
                    {n.is_dir ? '📁' : '📄'}
                  </span>
                )}
                <span className="flex min-w-0 flex-1 items-center gap-2">
                  {n.is_dir ? (
                    <a className="truncate font-medium" href={hashFor(root, n.path)}>
                      {n.name}
                    </a>
                  ) : opensInEditor(n.name, can('download')) ? (
                    <a className="truncate" href={`#/edit/${n.id}`}>
                      {n.name}
                    </a>
                  ) : n.thumb || (can('download') && fileKind(n.name)) ? (
                    <button className="truncate text-left hover:underline" onClick={() => setOpen({ ...n, root, download: can('download') })}>
                      {n.name}
                    </button>
                  ) : can('download') ? (
                    <a className="truncate" href={contentUrl(root, n.path)} download>
                      {n.name}
                    </a>
                  ) : (
                    <span className="truncate">{n.name}</span>
                  )}
                  {n.favourite && <span aria-label="Favourite">★</span>}
                  {n.tags?.map((t) => (
                    <a key={t} href={`#/tag/${encodeURIComponent(t)}`} className="hidden rounded-full bg-lane px-2 text-xs text-muted sm:inline">
                      {t}
                    </a>
                  ))}
                </span>
                <span className="hidden w-40 text-sm text-muted md:block">{when(n.modified)}</span>
                <span className="w-16 text-right text-sm text-muted">{n.is_dir ? '' : size(n.size)}</span>
                <button className="btn" aria-label={`Actions for ${n.name}`} onClick={() => setSelected(n)}>
                  ⋯
                </button>
              </div>
            )
          })}
        </div>
      </div>

      {open && <Viewer file={open} around={nodes.filter((n) => !n.is_dir && (n.thumb || fileKind(n.name))).map((n) => ({ ...n, root, download: can('download') }))} onClose={() => setOpen(null)} />}

      {selected && listing && (
        <Actions
          key={selected.id}
          root={root}
          dir={dir}
          node={selected}
          can={can}
          onClose={() => setSelected(null)}
          onChanged={() => {
            setSelected(null)
            load()
          }}
          onMarked={load}
        />
      )}
    </div>
  )
}

type ActionsProps = {
  root: string | null
  dir: string
  node: Node
  can: (p: 'write' | 'download' | 'share') => boolean
  onClose: () => void
  onChanged: () => void
  onMarked: () => void
}

function Actions({ root, dir, node, can, onClose, onChanged, onMarked }: ActionsProps) {
  const [versions, setVersions] = useState<Version[] | null>(null)
  const [error, setError] = useState('')
  const [view, setView] = useState<'main' | 'move' | 'share'>('main')
  const [favourite, setFavourite] = useState(!!node.favourite)
  const [tags, setTags] = useState(node.tags?.join(', ') ?? '')
  const run = (p: Promise<unknown>) => p.then(onChanged, (e) => setError(errorText(e)))
  const mark = (body: object) => api(`/nodes/${node.id}/mark`, body).then(onMarked, (e) => setError(errorText(e)))

  useEffect(() => {
    if (!node.is_dir) api<Version[]>(`/versions/${node.id}`).then(setVersions, (e) => setError(errorText(e)))
  }, [node])

  function rename() {
    const name = prompt('New name', node.name)?.trim()
    if (!name || name === node.name) return
    if (name.includes('/')) return setError("A name can't contain /.")
    run(api('/move', { root, from: node.path, to: join(dir, name) }))
  }

  if (view === 'move') {
    return (
      <FolderPicker
        title={`Move “${node.name}” to`}
        onClose={() => setView('main')}
        onPick={(to_root, folder) => run(api('/move', { root, from: node.path, to_root, to_home: !to_root, to: join(folder, node.name) }))}
        error={error}
      />
    )
  }
  if (view === 'share') return <Sharing node={node} onClose={() => setView('main')} />

  return (
    <Dialog title={node.name} onClose={onClose}>
      <div className="flex flex-wrap gap-2">
        {can('download') && (
          <a className="btn" href={contentUrl(root, node.path)} download>
            {node.is_dir ? 'Download zip' : 'Download'}
          </a>
        )}
        {can('share') && (
          <button className="btn" onClick={() => setView('share')}>
            Share
          </button>
        )}
        <button
          className="btn"
          onClick={() => {
            setFavourite(!favourite)
            mark({ favourite: !favourite })
          }}
        >
          {favourite ? '★ Favourite' : '☆ Favourite'}
        </button>
        {can('write') && (
          <>
            <button className="btn" onClick={rename}>
              Rename
            </button>
            <button className="btn" onClick={() => setView('move')}>
              Move
            </button>
            <button className="btn text-red-600" onClick={() => run(api('/trash', { root, path: node.path }))}>
              Delete
            </button>
          </>
        )}
      </div>
      <form
        className="mt-3 flex gap-2"
        onSubmit={(e) => {
          e.preventDefault()
          mark({ tags: tags.split(',').map((t) => t.trim()).filter(Boolean) })
        }}
      >
        <input className="field !py-1 !text-sm" placeholder="Tags, separated by commas" aria-label="Tags" value={tags} onChange={(e) => setTags(e.target.value)} />
        <button className="btn">Save</button>
      </form>
      {error && <p className="mt-2 text-sm text-red-600">{error}</p>}
      {!node.is_dir && (
        <>
          <h3 className="mt-4 mb-1 font-medium">Earlier versions</h3>
          {versions?.length === 0 && <p className="text-sm text-muted">None yet.</p>}
          <ul className="max-h-64 overflow-auto text-sm">
            {versions?.map((v) => (
              <li key={v.id} className="flex items-center gap-2 border-b border-line py-1.5">
                <span className="flex-1">
                  {when(v.created)} · {size(v.size)}
                </span>
                {can('download') && (
                  <a className="btn" href={`/api/versions/${node.id}/${v.id}/content`} download>
                    Download
                  </a>
                )}
                {can('write') && (
                  <button className="btn" onClick={() => run(api(`/versions/${node.id}/${v.id}/restore`, {}))}>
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
