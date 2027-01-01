import { useEffect, useRef } from 'react'
import type { LucideIcon } from 'lucide-react'

export type Tab = { id: string; label: string; icon: LucideIcon }

/** Kanb's row of tabs: an icon and a name each, scrolling sideways when they don't fit. */
export function Tabs({ tabs, at, base, label }: { tabs: Tab[]; at: string; base: string; label: string }) {
  const ref = useRef<HTMLElement>(null)
  useEffect(() => {
    // braces: newer browsers return a value here, which React would take for a cleanup function
    ref.current?.querySelector('[aria-current]')?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }, [at])
  return (
    <nav ref={ref} className="flex gap-1 overflow-x-auto overflow-y-hidden shadow-[inset_0_-1px_0_var(--border)] [scrollbar-width:none]" aria-label={label}>
      {tabs.map(({ id, label, icon: Icon }) => (
        <a
          key={id}
          href={`#/${base}/${id}`}
          aria-current={at === id ? 'page' : undefined}
          title={label}
          className={`flex shrink-0 items-center gap-1.5 border-b-2 px-3 py-2 text-sm font-medium whitespace-nowrap ${at === id ? 'border-accent text-ink' : 'border-transparent text-muted hover:text-ink'}`}
        >
          <Icon size={15} aria-hidden />
          {label}
        </a>
      ))}
    </nav>
  )
}
