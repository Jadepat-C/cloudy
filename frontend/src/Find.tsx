import { useEffect, useState } from 'react'
import { Image as ImageIcon, SearchX } from 'lucide-react'
import { api, day, errorText, hashFor, opensInEditor, size, thumbUrl, type Found } from './api'
import { FileMark } from './FileMark'
import { Empty, Page } from './ui'
import { Viewer, type Seen } from './Viewer'

export function Search({ text }: { text: string }) {
  const [found, setFound] = useState<Found[] | null>(null)
  const [error, setError] = useState('')
  const [open, setOpen] = useState<Seen | null>(null)
  useEffect(() => {
    setFound(null)
    setError('')
    let current = true
    api<Found[]>(`/search?q=${encodeURIComponent(text)}`).then(
      (f) => current && setFound(f),
      (e) => current && setError(errorText(e)),
    )
    return () => {
      current = false
    }
  }, [text])
  return (
    <Page title={`Search: ${text}`}>
      {error && <p className="p-3 text-sm text-danger">{error}</p>}
      {!found && !error && <p className="p-8 text-center text-muted">Searching…</p>}
      {found?.length === 0 && (
        <Empty icon={SearchX} title="Nothing found.">
          Try fewer words. New files take a minute or two to be read.
        </Empty>
      )}
      <ul>
        {found?.map((f) => (
          <li key={f.id} className="flex items-center gap-3 border-b border-line px-3 py-2">
            <FileMark name={f.name} folder={f.is_dir} thumb={f.thumb ? f : null} />
            <div className="min-w-0 flex-1">
              {f.is_dir ? (
                <a className="block truncate font-medium" href={hashFor(f.root, f.path)}>
                  {f.name}
                </a>
              ) : opensInEditor(f.name, f.download) ? (
                <a className="block truncate" href={`#/edit/${f.id}`}>
                  {f.name}
                </a>
              ) : (
                <button className="block max-w-full truncate text-left hover:underline" onClick={() => setOpen(f)}>
                  {f.name}
                </button>
              )}
              {f.snippet && <p className="truncate text-sm text-muted">{f.snippet}</p>}
              <a className="text-xs text-muted hover:underline" href={hashFor(f.root, f.path.split('/').slice(0, -1).join('/'))}>
                in {f.path.split('/').slice(0, -1).join(' / ') || (f.root ? 'a shared folder' : 'My files')}
              </a>
            </div>
            <span className="hidden text-sm text-muted md:block">{day(f.modified)}</span>
            <span className="w-16 text-right text-sm text-muted">{f.is_dir ? '' : size(f.size)}</span>
          </li>
        ))}
      </ul>
      {open && <Viewer file={open} onClose={() => setOpen(null)} />}
    </Page>
  )
}

const PAGE = 120

export function Photos() {
  const [photos, setPhotos] = useState<Found[] | null>(null)
  const [more, setMore] = useState(false)
  const [error, setError] = useState('')
  const [open, setOpen] = useState<Seen | null>(null)
  const load = (offset: number) =>
    api<Found[]>(`/photos?offset=${offset}`).then(
      (page) => {
        setPhotos((old) => (offset ? [...(old ?? []), ...page] : page))
        setMore(page.length === PAGE)
      },
      (e) => setError(errorText(e)),
    )
  useEffect(() => void load(0), [])
  return (
    <Page title="Photos">
      {error && <p className="p-4 text-sm text-danger">{error}</p>}
      {photos?.length === 0 && (
        <Empty icon={ImageIcon} title="No pictures or videos yet.">
          Upload some to any folder and they show up here, newest first.
        </Empty>
      )}
      <div className="grid grid-cols-3 gap-1 p-2 sm:grid-cols-4 lg:grid-cols-6">
        {photos?.map((p) => (
          <button key={p.id} className="aspect-square cursor-pointer overflow-hidden rounded-md bg-lane" title={p.name} onClick={() => setOpen(p)}>
            <img className="h-full w-full object-cover" src={thumbUrl(p)} alt={p.name} loading="lazy" />
          </button>
        ))}
      </div>
      {more && (
        <div className="p-3 text-center">
          <button className="btn" onClick={() => load(photos?.length ?? 0)}>
            Load more
          </button>
        </div>
      )}
      {open && <Viewer file={open} around={photos ?? []} onClose={() => setOpen(null)} />}
    </Page>
  )
}
