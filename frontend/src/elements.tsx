// Kanb's form elements: labelled fields, password boxes with an eye, on/off switches, small icon buttons and sections.
import { useState, type ComponentProps, type ReactNode } from 'react'
import { Copy, Dices, Eye, EyeOff, type LucideIcon } from 'lucide-react'
import { tell } from './ui'

export function Field({ label, hint, children }: { label: string; hint?: ReactNode; children: ReactNode }) {
  return (
    <label className="block space-y-1">
      <span className="block text-xs font-medium text-muted">{label}</span>
      {children}
      {hint && <span className="block text-xs text-muted">{hint}</span>}
    </label>
  )
}

export function PasswordInput({ className = '', ...p }: Omit<ComponentProps<'input'>, 'type'>) {
  const [shown, setShown] = useState(false)
  const Icon = shown ? EyeOff : Eye
  return (
    <span className="relative block">
      <input {...p} type={shown ? 'text' : 'password'} className={`field !pr-9 ${className}`} spellCheck={false} autoCapitalize="none" />
      <button
        type="button"
        className="absolute inset-y-0 right-0 flex w-9 cursor-pointer items-center justify-center rounded-r-md text-muted hover:text-ink"
        aria-label={shown ? 'Hide password' : 'Show password'}
        title={shown ? 'Hide password' : 'Show password'}
        aria-pressed={shown}
        onClick={() => setShown(!shown)}
      >
        <Icon size={16} />
      </button>
    </span>
  )
}

// no look-alikes: it may be read out or copied by hand
const generate = () => [...crypto.getRandomValues(new Uint32Array(16))].map((n) => 'abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789'[n % 55]).join('')

/** A password an admin types for someone: visible once generated, with ways to make a good one and copy it. */
export function GeneratedPassword({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const [shown, setShown] = useState(false)
  const Icon = shown ? EyeOff : Eye
  return (
    <div className="flex gap-1">
      <span className="relative block min-w-0 flex-1">
        <input className="field !pr-9 font-mono" type={shown ? 'text' : 'password'} aria-label="Password" autoComplete="new-password" spellCheck={false} autoCapitalize="none" minLength={8} required value={value} onChange={(e) => onChange(e.target.value)} />
        <button type="button" className="absolute inset-y-0 right-0 flex w-9 cursor-pointer items-center justify-center text-muted hover:text-ink" aria-label={shown ? 'Hide password' : 'Show password'} onClick={() => setShown(!shown)}>
          <Icon size={15} />
        </button>
      </span>
      <button
        type="button"
        className="btn shrink-0"
        title="Generate a password"
        onClick={() => {
          onChange(generate())
          setShown(true)
        }}
      >
        <Dices size={15} aria-hidden /> <span className="max-sm:sr-only">Generate</span>
      </button>
      <button type="button" className="btn shrink-0" aria-label="Copy password" title="Copy" disabled={!value} onClick={() => navigator.clipboard?.writeText(value).then(() => tell('Copied.'))}>
        <Copy size={15} />
      </button>
    </div>
  )
}

/** On/off switch. */
export function Toggle({ checked, onChange, label, disabled }: { checked: boolean; onChange: (v: boolean) => void; label: string; disabled?: boolean }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={`relative h-5 w-9 shrink-0 cursor-pointer rounded-full transition-colors disabled:cursor-default disabled:opacity-40 ${checked ? 'bg-accent' : 'bg-[light-dark(#d4d4d8,#52525b)]'}`}
    >
      <span className={`absolute top-0.5 h-4 w-4 rounded-full bg-white shadow transition-all ${checked ? 'left-4.5' : 'left-0.5'}`} />
    </button>
  )
}

/** A switch and what it does, on one line. */
export function Switch({ checked, onChange, children, disabled }: { checked: boolean; onChange: (v: boolean) => void; children: string; disabled?: boolean }) {
  return (
    <div className="flex items-center gap-2 text-sm">
      <Toggle checked={checked} onChange={onChange} label={children} disabled={disabled} />
      {/* the words work the switch too */}
      <span className={disabled ? 'text-muted' : 'cursor-pointer'} onClick={() => !disabled && onChange(!checked)}>
        {children}
      </span>
    </div>
  )
}

/** The small button at the end of a row. */
export function IconButton({ icon: Icon, label, danger, ...p }: { icon: LucideIcon; label: string; danger?: boolean } & ComponentProps<'button'>) {
  return (
    <button type="button" {...p} className={`shrink-0 cursor-pointer rounded-md p-1.5 text-muted disabled:pointer-events-none disabled:opacity-40 ${danger ? 'hover:bg-danger/10 hover:text-danger' : 'hover:bg-hover hover:text-ink'}`} aria-label={label} title={label}>
      <Icon size={15} />
    </button>
  )
}

/** A bordered list, one row under the other. Nothing at all when it is empty. */
export function Rows({ children, empty }: { children: ReactNode[]; empty?: string }) {
  if (!children.length) return empty ? <p className="text-sm text-muted">{empty}</p> : null
  return <ul className="divide-y divide-line rounded-lg border border-line bg-paper text-sm">{children}</ul>
}

export function Row({ title, sub, children }: { title: ReactNode; sub?: ReactNode; children?: ReactNode }) {
  return (
    <li className="flex items-center gap-3 px-3 py-2">
      <div className="min-w-0 flex-1">
        <div className="truncate font-medium">{title}</div>
        {sub && <div className="text-xs break-words text-muted">{sub}</div>}
      </div>
      {children}
    </li>
  )
}
