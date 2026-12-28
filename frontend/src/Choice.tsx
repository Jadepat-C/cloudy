import { useState } from 'react'
import { Check, ChevronDown } from 'lucide-react'

export type Option = { value: string; label: string; about: string }

/**
 * A choice between access levels that says what each one allows, where a plain dropdown only has room for names.
 * The list opens below, on a line of its own: put it in a row that wraps.
 */
export function Choice({ label, value, options, onChange, className = '' }: { label: string; value: string; options: Option[]; onChange: (value: string) => void; className?: string }) {
  const [open, setOpen] = useState(false)
  const now = options.find((o) => o.value === value)
  return (
    <>
      <button type="button" className={`btn justify-between ${className}`} aria-label={`${label}: ${now?.label ?? ''}`} aria-expanded={open} onClick={() => setOpen(!open)}>
        <span className="truncate">{now?.label}</span>
        <ChevronDown size={15} className={`shrink-0 ${open ? 'rotate-180' : ''}`} />
      </button>
      {open && (
        <ul className="order-last w-full basis-full overflow-hidden rounded-md border border-line" aria-label={label}>
          {options.map((o) => (
            <li key={o.value} className="border-b border-line last:border-0">
              <button
                type="button"
                aria-pressed={o.value === value}
                className={`flex w-full cursor-pointer items-start gap-2 px-3 py-2 text-left hover:bg-paper-2 ${o.value === value ? 'bg-paper-2' : ''}`}
                onClick={() => {
                  setOpen(false)
                  if (o.value !== value) onChange(o.value)
                }}
              >
                <Check size={16} className={`mt-0.5 shrink-0 text-accent ${o.value === value ? '' : 'invisible'}`} />
                <span>
                  <span className="block text-sm font-medium">{o.label}</span>
                  <span className="block text-xs text-muted">{o.about}</span>
                </span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </>
  )
}
