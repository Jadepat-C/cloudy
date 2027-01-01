import { useCallback, useEffect, useRef, useState } from 'react'
import { ChevronLeft, ChevronRight, type LucideIcon } from 'lucide-react'

export type Tab = { id: string; label: string; icon: LucideIcon }

/**
 * Kanb's row of tabs: an icon and a name each. It scrolls sideways when they don't fit, with an arrow on the side that
 * has more, and the mouse wheel moves it. `compact`: on a phone only the open tab shows its name.
 */
export function Tabs({ tabs, at, base, label, compact }: { tabs: Tab[]; at: string; base: string; label: string; compact?: boolean }) {
  const ref = useRef<HTMLElement>(null)
  const [more, setMore] = useState({ left: false, right: false })
  const measure = useCallback(() => {
    const el = ref.current
    // a pixel of slack: zoomed pages report fractional widths
    if (el) setMore({ left: el.scrollLeft > 1, right: el.scrollLeft + el.clientWidth < el.scrollWidth - 1 })
  }, [])
  useEffect(() => {
    const el = ref.current!
    const watch = new ResizeObserver(measure)
    watch.observe(el)
    const wheel = (e: WheelEvent) => {
      if (el.scrollWidth <= el.clientWidth || Math.abs(e.deltaX) > Math.abs(e.deltaY)) return
      e.preventDefault()
      el.scrollBy({ left: e.deltaY })
    }
    el.addEventListener('wheel', wheel, { passive: false })
    return () => {
      watch.disconnect()
      el.removeEventListener('wheel', wheel)
    }
  }, [measure])
  useEffect(() => {
    // braces: newer browsers return a value here, which React would take for a cleanup function
    ref.current?.querySelector('[aria-current]')?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
    measure()
  }, [at, measure])

  const arrow = (dir: 1 | -1) => (
    <button
      type="button"
      tabIndex={-1}
      aria-hidden
      onClick={() => ref.current?.scrollBy({ left: dir * ref.current.clientWidth * 0.7, behavior: 'smooth' })}
      className={`absolute inset-y-0 z-10 flex w-9 cursor-pointer items-center from-wall from-55% to-transparent text-muted hover:text-ink ${dir < 0 ? 'left-0 justify-start bg-gradient-to-r' : 'right-0 justify-end bg-gradient-to-l'}`}
    >
      {dir < 0 ? <ChevronLeft size={18} /> : <ChevronRight size={18} />}
    </button>
  )
  return (
    <div className="relative">
      {more.left && arrow(-1)}
      <nav ref={ref} onScroll={measure} className="flex items-center gap-1 overflow-x-auto overflow-y-hidden shadow-[inset_0_-1px_0_var(--border)] [scrollbar-width:none]" aria-label={label}>
        {tabs.map(({ id, label, icon: Icon }) => (
          <a
            key={id}
            href={`#/${base}/${id}`}
            aria-current={at === id ? 'page' : undefined}
            title={label}
            className={`flex shrink-0 items-center gap-1.5 border-b-2 px-3 py-2 text-sm font-medium whitespace-nowrap ${at === id ? 'border-accent text-ink' : 'border-transparent text-muted hover:text-ink'}`}
          >
            <Icon size={15} aria-hidden />
            <span className={compact && at !== id ? 'max-sm:sr-only' : ''}>{label}</span>
          </a>
        ))}
      </nav>
      {more.right && arrow(1)}
    </div>
  )
}
