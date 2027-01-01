import { lazy, Suspense, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type PointerEvent } from 'react'
import { api, contentUrl, day, fileKind, size, thumbUrl } from './api'
import { beside } from './md/images'
import { FileMark } from './FileMark'

/** A file or folder that resting the pointer on shows a little of. */
export type Glimpsed = { id: string; name: string; path: string; is_dir: boolean; size: number; modified: number; thumb?: boolean; root: string | null; download: boolean }

const Markdown = lazy(() => import('./md/Markdown').then((m) => ({ default: m.Markdown })))

type Shown = { file: Glimpsed; x: number; top: number; bottom: number }
let shown: Shown | null = null
let timer = 0
const listeners = new Set<() => void>()
const show = (next: Shown | null) => {
  if (next === shown) return
  shown = next
  listeners.forEach((l) => l())
}
const hide = () => {
  clearTimeout(timer)
  show(null)
}
// anything that means the person is now doing something else
for (const what of ['pointerdown', 'keydown', 'wheel', 'scroll', 'dragstart', 'contextmenu', 'hashchange', 'blur']) addEventListener(what, hide, true)

/** Spread onto the row. Only a mouse hovers: a finger would open it by accident. */
export const glimpse = (file: Glimpsed) => ({
  onPointerEnter: (e: PointerEvent<HTMLElement>) => {
    if (e.pointerType !== 'mouse' || e.buttons) return
    const row = e.currentTarget
    const x = e.clientX
    clearTimeout(timer)
    timer = window.setTimeout(() => {
      // not over a menu or a dialog that opened meanwhile
      if (!row.isConnected || document.querySelector('dialog[open], [role=menu]:popover-open')) return
      const box = row.getBoundingClientRect()
      show({ file, x, top: box.top, bottom: box.bottom })
    }, 600)
  },
  onPointerLeave: hide,
})

export function GlimpseLayer() {
  const now = useSyncExternalStore(
    (l) => (listeners.add(l), () => void listeners.delete(l)),
    () => shown,
  )
  return now && <Card key={now.file.id} {...now} />
}

const WIDTH = 320

function Card({ file, x, top, bottom }: Shown) {
  const box = useRef<HTMLDivElement>(null)
  const [at, setAt] = useState({ left: 0, top: 0, visibility: 'hidden' as 'hidden' | 'visible' })
  // below the row, or above it where there is no room; again whenever the content changes its height
  useLayoutEffect(() => {
    const el = box.current!
    const place = () => {
      const h = el.offsetHeight
      const under = bottom + 6 + h <= innerHeight - 8
      setAt({
        left: Math.max(8, Math.min(x + 12, innerWidth - WIDTH - 8)),
        top: under ? bottom + 6 : Math.max(8, top - h - 6),
        visibility: 'visible',
      })
    }
    place()
    const watch = new ResizeObserver(place)
    watch.observe(el)
    return () => watch.disconnect()
  }, [x, top, bottom])
  return (
    // out of the pointer's way, so that it never takes a click meant for what is under it
    <div ref={box} role="tooltip" className="sheet pointer-events-none fixed z-40 space-y-2 border border-line p-3 text-sm !shadow-xl" style={{ ...at, width: WIDTH }}>
      <Inside file={file} />
      <div className="flex items-baseline gap-2">
        <span className="min-w-0 flex-1 font-medium break-words">{file.name}</span>
      </div>
      <div className="text-xs text-muted">
        {file.is_dir ? 'Folder' : size(file.size)} · changed {day(file.modified)}
      </div>
    </div>
  )
}

function Inside({ file }: { file: Glimpsed }) {
  const [broken, setBroken] = useState(false)
  const kind = fileKind(file.name)
  if (file.is_dir) return <Folder file={file} />
  if (file.thumb && !broken)
    return <img className="max-h-64 w-full rounded-md bg-paper-2 object-contain" src={thumbUrl(file, true)} alt="" onError={() => setBroken(true)} />
  if (kind === 'text' && file.download) return <Text file={file} />
  return (
    <div className="flex justify-center rounded-md bg-paper-2 py-6">
      <FileMark name={file.name} folder={false} thumb={null} />
    </div>
  )
}

const START = 4000

function Text({ file }: { file: Glimpsed }) {
  const [text, setText] = useState<string | null>(null)
  useEffect(() => {
    const gone = new AbortController()
    fetch(contentUrl(file.root, file.path), { headers: { range: `bytes=0-${START - 1}` }, signal: gone.signal })
      .then(async (r) => (r.ok ? new TextDecoder().decode(await r.arrayBuffer()) : ''))
      .then(setText, () => {})
    return () => gone.abort()
  }, [file])
  if (text === null) return <p className="text-xs text-muted">Loading…</p>
  if (!text.trim()) return <p className="text-xs text-muted">Nothing written in it.</p>
  return (
    <div className="max-h-56 overflow-hidden border-b border-line pb-2 [mask-image:linear-gradient(black_80%,transparent)]">
      {/\.(md|markdown)$/i.test(file.name) ? (
        <Suspense>
          <Markdown source={text} compact resolve={beside(file.root, file.path)} />
        </Suspense>
      ) : (
        <pre className="text-xs break-words whitespace-pre-wrap">{text}</pre>
      )}
    </div>
  )
}

type Inner = { name: string; is_dir: boolean }

function Folder({ file }: { file: Glimpsed }) {
  const [entries, setEntries] = useState<Inner[] | null>(null)
  useEffect(() => {
    let gone = false
    const query = new URLSearchParams({ path: file.path, ...(file.root ? { root: file.root } : {}) })
    api<{ entries: Inner[] }>(`/files?${query}`).then(
      (l) => gone || setEntries(l.entries),
      () => {},
    )
    return () => {
      gone = true
    }
  }, [file])
  if (!entries) return <p className="text-xs text-muted">Loading…</p>
  if (!entries.length) return <p className="text-xs text-muted">This folder is empty.</p>
  return (
    <ul className="space-y-1 border-b border-line pb-2">
      {entries.slice(0, 8).map((e) => (
        <li key={e.name} className="flex items-center gap-2">
          <FileMark name={e.name} folder={e.is_dir} thumb={null} />
          <span className="min-w-0 truncate">{e.name}</span>
        </li>
      ))}
      {entries.length > 8 && <li className="text-xs text-muted">and {entries.length - 8} more</li>}
    </ul>
  )
}
