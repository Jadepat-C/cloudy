import { useState, type DragEvent, type KeyboardEvent, type ReactNode } from 'react'

const TYPE = 'application/x-cloudy-menu'
const KEY = 'menu-order'
let dragged = ''

function saved(): string[] {
  try {
    const order: unknown = JSON.parse(localStorage.getItem(KEY) ?? '[]')
    return Array.isArray(order) ? order.filter((n) => typeof n === 'string') : []
  } catch {
    return []
  }
}

/** The menu in the order this browser's user chose. Entries added to Cloudy later come after their usual neighbour. */
export function useMenuOrder<T extends { name: string }>(entries: T[]) {
  const [order, setOrder] = useState(saved)
  // an entry the saved order doesn't know goes after the one it follows to begin with
  const ranked = [...order]
  entries.forEach((e, i) => {
    if (ranked.includes(e.name)) return
    const before = i ? ranked.indexOf(entries[i - 1]!.name) : -1
    ranked.splice(before >= 0 ? before + 1 : i ? ranked.length : 0, 0, e.name)
  })
  const shown = [...entries].sort((a, b) => ranked.indexOf(a.name) - ranked.indexOf(b.name))
  /** Puts `name` just before or after `next`. */
  const place = (name: string, next: string, after: boolean) => {
    if (name === next) return
    const names = shown.map((e) => e.name).filter((n) => n !== name)
    names.splice(names.indexOf(next) + (after ? 1 : 0), 0, name)
    localStorage.setItem(KEY, JSON.stringify(names))
    setOrder(names)
  }
  return { shown, place }
}

type Drop = { over: boolean; handlers: { onDragOver: (e: DragEvent) => void; onDragLeave: (e: DragEvent) => boolean | void; onDrop: (e: DragEvent) => void } }

/** One line of the menu: it can be dragged to another spot, and may also take files dropped on it (`drop`). */
export function MenuEntry({ name, names, place, drop, children }: { name: string; names: string[]; place: (name: string, next: string, after: boolean) => void; drop: Drop | null; children: ReactNode }) {
  const [line, setLine] = useState<'above' | 'below' | null>(null)
  const moving = (e: DragEvent) => e.dataTransfer.types.includes(TYPE)
  const lower = (e: DragEvent) => {
    const box = e.currentTarget.getBoundingClientRect()
    return e.clientY > box.top + box.height / 2
  }
  const step = (e: KeyboardEvent<HTMLDivElement>) => {
    const by = e.key === 'ArrowUp' ? -1 : e.key === 'ArrowDown' ? 1 : 0
    const next = names[names.indexOf(name) + by]
    if (!e.altKey || !by || !next) return
    e.preventDefault()
    const focused = e.target as HTMLElement
    place(name, next, by > 0)
    requestAnimationFrame(() => focused.focus())
  }
  return (
    <div
      className={`relative flex shrink-0 flex-col rounded-md ${drop?.over ? 'bg-accent-soft ring-2 ring-accent' : ''}`}
      onKeyDown={step}
      onDragStart={(e) => {
        dragged = name
        e.dataTransfer.clearData()
        e.dataTransfer.setData(TYPE, name)
        e.dataTransfer.effectAllowed = 'move'
      }}
      onDragOver={(e) => {
        if (!moving(e)) return drop?.handlers.onDragOver(e)
        e.preventDefault()
        setLine(dragged === name ? null : lower(e) ? 'below' : 'above')
      }}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setLine(null)
        drop?.handlers.onDragLeave(e)
      }}
      onDrop={(e) => {
        setLine(null)
        if (!moving(e)) return drop?.handlers.onDrop(e)
        e.preventDefault()
        place(dragged, name, lower(e))
      }}
    >
      {line && <span className={`pointer-events-none absolute inset-x-1 h-0.5 rounded bg-accent ${line === 'above' ? '-top-0.5' : '-bottom-0.5'}`} />}
      {children}
    </div>
  )
}
