import { createPortal } from 'react-dom'
// The shared pieces: dialogs, questions, messages, menus and the shapes pages are made of.
import { Check, EllipsisVertical, X, type LucideIcon } from 'lucide-react'
import { useEffect, useId, useLayoutEffect, useRef, useState, useSyncExternalStore, type FormEvent, type ReactNode } from 'react'
import { errorText } from './api'

export function Dialog({ title, onClose, children, side, wide, guard }: { title: string; onClose: () => void; children: ReactNode; side?: boolean; wide?: boolean; guard?: boolean }) {
  const ref = useRef<HTMLDialogElement>(null)
  const heading = useId()
  useEffect(() => {
    if (!ref.current?.open) {
      ref.current?.showModal()
      // React's autoFocus runs before the dialog is open and is lost
      ref.current?.querySelector<HTMLElement>('[data-autofocus]')?.focus()
      changed()
    }
    // once it is gone, the toasts move back out
    return () => void setTimeout(changed)
  }, [])
  return (
    <dialog ref={ref} aria-labelledby={heading} onClose={onClose}
      // `guard`: it stays open until the owner takes it away, so that the owner can ask first
      onCancel={(e) => guard && e.target === ref.current && (e.preventDefault(), onClose())}
      onClick={(e) => e.target === ref.current && (guard ? onClose() : ref.current.close())} className={`${side ? 'drawer' : 'modal rounded-xl'} ${wide ? '!w-[min(56rem,calc(100vw-2rem))] !max-w-none' : ''} border border-line p-0 shadow-xl`}>
      {/* the padding is inside, so that only a click on the backdrop reaches the dialog itself */}
      <div className="flex items-center justify-between gap-3 border-b border-line px-5 py-3">
        <h2 id={heading} className="min-w-0 text-base font-semibold break-words">
          {title}
        </h2>
        <button className="shrink-0 cursor-pointer rounded p-1 text-muted hover:bg-hover" aria-label="Close" onClick={onClose}>
          <X size={18} />
        </button>
      </div>
      <div className="p-5">{children}</div>
    </dialog>
  )
}

// ---------- questions and messages: kept outside the pages, so they work even as one is leaving ----------

type Question = { key: number; title: string; body?: string; action: string; danger?: boolean; value?: string; label?: string; secret?: boolean; long?: boolean; stem?: boolean; done: (answer: string | null) => void }
type Toast = { key: number; text: string; bad?: boolean; undo?: () => void }
let questions: Question[] = []
let toasts: Toast[] = []
let key = 0
const listeners = new Set<() => void>()
const changed = () => listeners.forEach((l) => l())
const subscribe = (l: () => void) => (listeners.add(l), () => void listeners.delete(l))

function question(q: Omit<Question, 'key' | 'done'>) {
  return new Promise<string | null>((done) => {
    questions = [...questions, { ...q, key: ++key, done }]
    changed()
  })
}

/** Asks for a line of text. Null if the person backs out. */
export const ask = (title: string, { value = '', label = title, action = 'OK', body = '', secret = false, long = false, stem = false } = {}) => question({ title, value, label, action, body, secret, long, stem })

/** Asks before something that matters. */
export const confirmAsk = (title: string, { body = '', action = 'OK', danger = false } = {}) => question({ title, body, action, danger }).then((a) => a !== null)

const dismiss = (k: number) => {
  toasts = toasts.filter((t) => t.key !== k)
  changed()
}

/** A short note at the bottom of the screen. */
export function tell(text: string, { bad = false, undo }: { bad?: boolean; undo?: () => void } = {}) {
  const t = { key: ++key, text, bad, undo }
  toasts = [...toasts.slice(-2), t]
  changed()
  // problems stay until they are closed
  if (!bad) setTimeout(() => dismiss(t.key), undo ? 8000 : 4000)
  return () => dismiss(t.key)
}

const topmost = (): HTMLElement => [...document.querySelectorAll<HTMLElement>('dialog:modal')].pop() ?? document.body

function Ask({ q }: { q: Question }) {
  const [value, setValue] = useState(q.value ?? '')
  const answered = useRef(false)
  const answer = (a: string | null) => {
    if (answered.current) return
    answered.current = true
    questions = questions.filter((x) => x.key !== q.key)
    changed()
    q.done(a)
  }
  const submit = (e: FormEvent) => {
    e.preventDefault()
    answer(q.value === undefined ? '' : value)
  }
  return (
    <Dialog title={q.title} onClose={() => answer(null)}>
      <form onSubmit={submit} className="space-y-4">
        {q.body && <p className="text-sm text-muted">{q.body}</p>}
        {q.long && <textarea className="field h-48 text-sm" aria-label={q.label} data-autofocus value={value} onChange={(e) => setValue(e.target.value)} onFocus={(e) => e.target.select()} />}
        {q.value !== undefined && !q.long && (
          <input
            type={q.secret ? 'password' : 'text'}
            autoComplete={q.secret ? 'new-password' : 'off'}
            className="field"
            aria-label={q.label}
            data-autofocus
            value={value}
            onChange={(e) => setValue(e.target.value)}
            // ready to be typed over; a file name (stem) keeps its extension
            onFocus={(e) => e.target.setSelectionRange(0, q.stem && e.target.value.lastIndexOf('.') > 0 ? e.target.value.lastIndexOf('.') : e.target.value.length)}
          />
        )}
        <div className="flex justify-end gap-2">
          <button type="button" className="btn" onClick={() => answer(null)}>
            Cancel
          </button>
          <button className={q.danger ? 'btn-danger' : 'btn-primary'} data-autofocus={q.value === undefined && !q.danger ? true : undefined}>
            {q.action}
          </button>
        </div>
      </form>
    </Dialog>
  )
}

/** Mounted once, around the whole app. */
export function Messages() {
  const open = useSyncExternalStore(subscribe, () => questions)
  const shown = useSyncExternalStore(subscribe, () => toasts)
  const host = useSyncExternalStore(subscribe, topmost)
  return (
    <>
      {open[0] && <Ask key={open[0].key} q={open[0]} />}
      {createPortal(
        // a click on a toast is not a click on the backdrop behind it
        <div onClick={(e) => e.stopPropagation()} className="pointer-events-none fixed inset-x-0 bottom-20 z-50 flex flex-col items-center gap-2 px-3 md:bottom-4" aria-live="polite">
        {shown.map((t) => (
          <div key={t.key} className="toast pointer-events-auto flex max-w-lg items-center gap-3 rounded-lg bg-ink py-2 pr-2 pl-4 text-sm text-paper shadow-xl">
            <span className="min-w-0 break-words">{t.text}</span>
            {t.undo && (
              <button className="cursor-pointer rounded-md px-2 py-1 font-semibold hover:bg-white/15" onClick={() => (dismiss(t.key), t.undo!())}>
                Undo
              </button>
            )}
            <button className="cursor-pointer rounded-md p-1 hover:bg-white/15" aria-label="Dismiss" onClick={() => dismiss(t.key)}>
              <X size={14} />
            </button>
          </div>
        ))}
        </div>,
        host,
      )}
    </>
  )
}

// ---------- menus ----------

export type MenuItem =
  | {
      label: string
      icon?: LucideIcon
      danger?: boolean
      onSelect?: () => void
      href?: string
      download?: boolean
      /** one of a set of choices; the chosen one is ticked */
      checked?: boolean
      /** words over a group of items, and a line above them */
      heading?: boolean
      line?: boolean
    }
  | false
  | null
  | undefined

/**
 * A button and the short list it opens. Escape or a click elsewhere closes it; arrow keys move through it.
 * Inside an element marked `data-context`, a right-click on that element opens it too, at the pointer, with `context`
 * instead of `items` if given. Shift and right-click leaves the browser its own menu.
 */
export function Menu({ label, items, context, className = 'btn-icon', children }: { label: string; items: MenuItem[]; context?: MenuItem[]; className?: string; children?: ReactNode }) {
  const id = useId()
  const button = useRef<HTMLButtonElement>(null)
  const list = useRef<HTMLDivElement>(null)
  const [open, setOpen] = useState(false)
  // where the right-click was; null when the button opened it
  const point = useRef<{ x: number; y: number } | null>(null)

  const place = () => {
    const at = button.current!.getBoundingClientRect()
    const menu = list.current!
    const { offsetWidth: w, offsetHeight: h } = menu
    if (point.current) {
      const { x, y } = point.current
      menu.style.left = `${Math.max(8, Math.min(x, innerWidth - w - 8))}px`
      menu.style.top = `${Math.max(8, y + h + 8 > innerHeight ? y - h : y)}px`
      return
    }
    menu.style.left = `${Math.max(8, Math.min(at.right - w, innerWidth - w - 8))}px`
    menu.style.top = `${at.bottom + h + 8 > innerHeight ? Math.max(8, at.top - h - 4) : at.bottom + 4}px`
  }
  const move = (by: number) => {
    const all = [...list.current!.querySelectorAll<HTMLElement>('[role=menuitem]')]
    all[(all.indexOf(document.activeElement as HTMLElement) + by + all.length) % all.length]?.focus()
  }
  const close = () => list.current?.hidePopover()
  // placed once the items exist, or its height is not known
  useLayoutEffect(() => {
    if (!open) return
    place()
    list.current!.querySelector<HTMLElement>('[role=menuitem]')?.focus()
  }, [open])
  useEffect(() => {
    const host = button.current!.closest<HTMLElement>('[data-context]')
    if (!host) return
    const show = () => {
      list.current?.showPopover()
      setOpen(true)
      requestAnimationFrame(() => list.current && place())
    }
    const on = (e: MouseEvent) => {
      // something inside has its own, or this is a field where one wants to paste
      if (e.defaultPrevented || e.shiftKey || (e.target as Element).closest('textarea, input:not([type=checkbox])')) return
      e.preventDefault()
      if (list.current?.contains(e.target as Node)) return
      point.current = { x: e.clientX, y: e.clientY }
      // where the menu comes on pressing, letting go would count as a click elsewhere and close it again
      if (e.buttons) addEventListener('pointerup', () => setTimeout(show), { once: true })
      else show()
    }
    host.addEventListener('contextmenu', on)
    return () => host.removeEventListener('contextmenu', on)
  }, [])

  return (
    <>
      <button ref={button} onClick={() => (point.current = null)} type="button" className={className} aria-label={label} title={label} aria-haspopup="menu" aria-expanded={open} popoverTarget={id}>
        {children ?? <EllipsisVertical size={18} />}
      </button>
      <div
        ref={list}
        id={id}
        popover="auto"
        role="menu"
        aria-label={label}
        className="menu max-h-[70dvh] min-w-44 overflow-auto rounded-lg border border-line p-1 text-sm shadow-lg"
        onToggle={(e) => setOpen(e.newState === 'open')}
        onKeyDown={(e) => {
          if (e.key === 'ArrowDown') (e.preventDefault(), move(1))
          if (e.key === 'ArrowUp') (e.preventDefault(), move(-1))
        }}
      >
        {open &&
          ((point.current && context) || items).map((item) => {
            if (!item) return null
            if (item.heading)
              return (
                <div key={item.label} role="presentation" className={`px-2 py-1 text-xs text-muted ${item.line ? 'mt-1 border-t border-line pt-2' : ''}`}>
                  {item.label}
                </div>
              )
            const Icon = item.icon
            const inner = (
              <>
                {Icon && <Icon size={14} className={item.danger ? '' : 'text-muted'} />}
                {item.label}
                {item.checked && <Check size={14} className="ml-auto text-accent" aria-label="Chosen" />}
              </>
            )
            const style = `flex w-full cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-left whitespace-nowrap hover:bg-hover focus:bg-hover focus:outline-none pointer-coarse:py-2.5 ${item.line ? 'mt-1 border-t border-line' : ''} ${item.danger ? 'text-danger' : ''}`
            return item.href ? (
              <a key={item.label} role="menuitem" className={style} href={item.href} download={item.download} onClick={() => (close(), item.onSelect?.())}>
                {inner}
              </a>
            ) : (
              // closed first, then run at once: file and save pickers only open straight from a click
              <button key={item.label} type="button" role="menuitem" className={style} onClick={() => (close(), item.onSelect?.())}>
                {inner}
              </button>
            )
          })}
      </div>
    </>
  )
}

// ---------- pages ----------

/** A page's sheet: its title, what can be done, and the content below. */
export function Page({ title, actions, children }: { title: ReactNode; actions?: ReactNode; children: ReactNode }) {
  return (
    <section className="sheet flex min-h-0 flex-1 flex-col">
      <header className="flex min-h-14 flex-wrap items-center gap-2 border-b border-line px-4 py-2">
        <h1 className="min-w-0 flex-1 text-xl font-semibold">{title}</h1>
        {actions}
      </header>
      <div className="min-h-0 flex-1 overflow-auto">{children}</div>
    </section>
  )
}

/** Nothing here: says what would be, and how to put it there. */
export function Empty({ icon: Icon, title, children }: { icon: LucideIcon; title: string; children?: ReactNode }) {
  return (
    <div className="flex flex-col items-center gap-2 px-6 py-14 text-center">
      <Icon size={36} strokeWidth={1.4} className="text-muted" aria-hidden />
      <p className="font-medium">{title}</p>
      {children && <div className="max-w-sm text-sm text-muted">{children}</div>}
    </div>
  )
}

/** Runs a form action and shows what happened. */
export function useAction() {
  const [message, setMessage] = useState('')
  const run = async (work: () => Promise<string>) => {
    try {
      setMessage(await work())
    } catch (e) {
      setMessage(errorText(e))
    }
  }
  return { message, run }
}

export function Card({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="sheet space-y-3 p-5">
      <h2 className="font-semibold">{title}</h2>
      {children}
    </section>
  )
}
