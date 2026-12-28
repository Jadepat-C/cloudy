import { useCallback, useEffect, useRef, useState } from 'react'
import { Download, Image as ImageIcon, Play, Share2, Upload, Video } from 'lucide-react'
import { api, contentUrl, errorText, thumbUrl, type Found } from './api'
import { MOVED, useDrop } from './dnd'
import { Empty, Menu, Page, tell } from './ui'
import { Sharing } from './Sharing'
import { addUploads, picked, useUploaded } from './uploads'
import { Viewer, type Seen } from './Viewer'

const PAGE = 120

const KINDS = {
  photos: { title: 'Photos', folder: 'Photos', icon: ImageIcon, what: 'pictures', accept: 'image/*,.heic,.heif,.dng,.cr2,.cr3,.nef,.arw,.orf,.rw2,.raf' },
  videos: { title: 'Videos', folder: 'Videos', icon: Video, what: 'videos', accept: 'video/*,.mkv,.avi,.mts,.m2ts' },
}

/** The pictures, or the videos, in the one folder that belongs to this page. */
export function Gallery({ kind }: { kind: keyof typeof KINDS }) {
  const { title, folder, icon, what, accept } = KINDS[kind]
  const [items, setItems] = useState<Found[] | null>(null)
  const [more, setMore] = useState(false)
  const [error, setError] = useState('')
  const [open, setOpen] = useState<Seen | null>(null)
  const [sharing, setSharing] = useState<Found | null>(null)
  const pages = useRef(1)
  const input = useRef<HTMLInputElement>(null)

  // every page that has been asked for, so that reading again doesn't fold the list back to the first
  const load = useCallback(async () => {
    try {
      const all: Found[] = []
      let full = true
      for (let i = 0; full && i < pages.current; i++) {
        const page = await api<Found[]>(`/${kind}?offset=${i * PAGE}`)
        all.push(...page)
        full = page.length === PAGE
      }
      setItems(all)
      setMore(full)
      setError('')
    } catch (e) {
      setError(errorText(e))
    }
  }, [kind])
  useEffect(() => void load(), [load])
  useUploaded(load)
  useEffect(() => {
    addEventListener(MOVED, load)
    return () => removeEventListener(MOVED, load)
  }, [load])
  // thumbnails are made a little after a file arrives: look again for a few minutes
  const waiting = !!items?.some((i) => !i.thumb)
  useEffect(() => {
    if (!waiting) return
    let left = 30
    const timer = setInterval(() => (left-- ? void load() : clearInterval(timer)), 10_000)
    return () => clearInterval(timer)
  }, [waiting, load])

  const drop = useDrop(null, folder, folder)
  const Icon = icon
  const choose = () => input.current?.click()

  return (
    <div className="contents" {...drop.handlers}>
      <Page title={title}>
        <div className="flex flex-wrap items-center gap-3 px-3 pt-2">
          <button className="btn" onClick={choose}>
            <Upload size={16} /> Upload {what}
          </button>
          <a className="text-sm text-muted hover:underline" href={`#/files/${folder}`}>
            Open the {folder} folder
          </a>
          <input
            ref={input}
            type="file"
            multiple
            hidden
            accept={accept}
            onChange={(e) => {
              const files = e.target.files ?? []
              if (files.length) tell(`Uploading to your ${folder} folder.`)
              addUploads(picked(files), null, folder)
              e.target.value = ''
            }}
          />
        </div>
        {error && <p className="p-4 text-sm text-danger">{error}</p>}
        {items?.length === 0 && (
          <Empty icon={icon} title={`No ${what} yet.`}>
            This page shows only the {what} in your {folder} folder. Upload here, drop files onto the page, or move them into that folder under Files.
          </Empty>
        )}
        <div className={`grid grid-cols-3 gap-1 p-2 sm:grid-cols-4 lg:grid-cols-6 ${drop.over ? 'rounded-md outline-2 outline-accent' : ''}`}>
          {items?.map((p) => (
            <div key={p.id} data-context className="relative">
              <Menu
                label={`Actions for ${p.name}`}
                className="hidden"
                items={[
                  { label: 'Share', icon: Share2, onSelect: () => setSharing(p) },
                  { label: 'Download', icon: Download, href: contentUrl(p.root, p.path), download: true },
                ]}
              />
            <button className="relative flex aspect-square w-full cursor-pointer items-center justify-center overflow-hidden rounded-md bg-lane" title={p.name} aria-label={p.name} onClick={() => setOpen(p)}>
              {p.thumb ? (
                <img className="h-full w-full object-cover" src={thumbUrl(p)} alt="" loading="lazy" />
              ) : (
                <span className="flex w-full flex-col items-center gap-1 p-2 text-muted">
                  <Icon size={28} />
                  <span className="max-w-full truncate text-xs">{p.name}</span>
                </span>
              )}
              {kind === 'videos' && p.thumb && <Play size={28} className="absolute fill-white text-white drop-shadow-md" />}
            </button>
              <button className="absolute top-1 right-1 flex size-7 cursor-pointer items-center justify-center rounded-md bg-paper/90 shadow" aria-label={`Share ${p.name}`} title="Share or make a public link" onClick={() => setSharing(p)}>
                <Share2 size={15} />
              </button>
            </div>
          ))}
        </div>
        {more && (
          <div className="p-3 text-center">
            <button className="btn" onClick={() => (pages.current++, void load())}>
              Load more
            </button>
          </div>
        )}
        {open && <Viewer file={open} around={items ?? []} onClose={() => setOpen(null)} />}
        {sharing && <Sharing node={sharing} onClose={() => setSharing(null)} />}
      </Page>
    </div>
  )
}
