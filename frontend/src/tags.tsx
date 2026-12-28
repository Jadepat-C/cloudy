import { Check, Tag as TagIcon, Trash2 } from 'lucide-react'
import { useEffect, useState, useSyncExternalStore } from 'react'
import { api, ApiError, fail, type Node } from './api'
import { useDropItems } from './dnd'
import { ask, confirmAsk, Dialog, Empty, Page, tell } from './ui'

export type Label = { name: string; color: string }
export const COLORS = ['grey', 'red', 'orange', 'yellow', 'green', 'blue', 'purple']

/** Sent when tags changed: what lists files reads them again, keeping what is selected. */
export const TAGGED = 'cloudy:tagged'

// one list for every place that shows a tag
let labels: Label[] | null = null
const listeners = new Set<() => void>()
const emit = () => listeners.forEach((l) => l())
const load = () => api<Label[]>('/tags').then((l) => ((labels = l), emit()), () => {})
function subscribe(l: () => void) {
  if (!listeners.size) void load()
  listeners.add(l)
  return () => {
    listeners.delete(l)
    // signed out, or in the editor: don't show another time's (or person's) list later
    if (!listeners.size) labels = null
  }
}
export const useLabels = () => useSyncExternalStore(subscribe, () => labels)

/** After any change to tags: read them again, and whatever lists files. */
async function changed() {
  await load()
  dispatchEvent(new Event(TAGGED))
}
const send = (path: string, body: unknown) => api(path, body).then(changed)

export const addTag = (nodes: Node[], name: string) =>
  send('/tags/apply', { nodes: nodes.map((n) => n.id), add: [name] }).then(
    () => tell(`Tagged ${nodes.length === 1 ? `“${nodes[0]!.name}”` : `${nodes.length} items`} “${name}”.`),
    fail,
  )

const href = (name: string) => `#/tag/${encodeURIComponent(name)}`
const colorOf = (all: Label[] | null, name: string) => all?.find((t) => t.name === name)?.color ?? 'grey'

/** A file's tags in a list: chips, or just their colours where there is no room. */
export function Chips({ names, full }: { names: string[]; full?: boolean }) {
  const all = useLabels()
  return (
    <>
      {names.map((t) => (
        <a key={t} href={href(t)} data-tag={colorOf(all, t)} className={`tag-chip max-w-32 shrink-0 truncate ${full ? '' : 'hidden sm:inline'}`}>
          {t}
        </a>
      ))}
      {!full && names.length > 0 && (
        <span className="flex shrink-0 gap-0.5 sm:hidden" role="img" aria-label={`Tags: ${names.join(', ')}`}>
          {names.slice(0, 3).map((t) => (
            <span key={t} data-tag={colorOf(all, t)} className="tag-dot" />
          ))}
        </span>
      )}
    </>
  )
}

/** Ticks tags on and off for one or several files. A tag only some of them carry shows as mixed. */
export function TagPicker({ nodes, onClose }: { nodes: Node[]; onClose: () => void }) {
  const all = useLabels()
  const [text, setText] = useState('')
  const [counts, setCounts] = useState(() => {
    const c = new Map<string, number>()
    for (const n of nodes) for (const t of n.tags ?? []) c.set(t, (c.get(t) ?? 0) + 1)
    return c
  })
  const wanted = text.trim()
  const same = all?.find((t) => t.name.toLowerCase() === wanted.toLowerCase())
  const shown = (all ?? []).filter((t) => t.name.toLowerCase().includes(wanted.toLowerCase()))

  const set = (name: string, on: boolean) =>
    send('/tags/apply', { nodes: nodes.map((n) => n.id), add: on ? [name] : [], remove: on ? [] : [name] }).then(
      () => setCounts((c) => new Map(c).set(name, on ? nodes.length : 0)),
      fail,
    )

  return (
    <Dialog title={nodes.length === 1 ? `Tags for “${nodes[0]!.name}”` : `Tags for ${nodes.length} items`} onClose={onClose}>
      <form
        className="flex gap-2"
        onSubmit={(e) => {
          e.preventDefault()
          if (wanted) void set(same?.name ?? wanted, true).then(() => setText(''))
        }}
      >
        <input className="field !py-1.5 !text-sm" data-autofocus placeholder="Find or create a tag" aria-label="Find or create a tag" maxLength={50} value={text} onChange={(e) => setText(e.target.value)} />
        <button className="btn shrink-0" disabled={!wanted}>
          {same || !wanted ? 'Add' : 'Create'}
        </button>
      </form>
      <ul className="mt-2 max-h-64 overflow-y-auto">
        {shown.map((t) => {
          const count = counts.get(t.name) ?? 0
          return (
            <li key={t.name}>
              <label className="flex cursor-pointer items-center gap-2 rounded px-1 py-1.5 hover:bg-paper-2">
                <input
                  type="checkbox"
                  className="size-4"
                  checked={count === nodes.length}
                  ref={(e) => void (e && (e.indeterminate = count > 0 && count < nodes.length))}
                  onChange={() => void set(t.name, count !== nodes.length)}
                />
                <span data-tag={t.color} className="tag-dot" />
                <span className="min-w-0 truncate">{t.name}</span>
              </label>
            </li>
          )
        })}
      </ul>
      {all?.length === 0 && !wanted && <p className="text-sm text-muted">No tags yet. Type a name to make the first.</p>}
    </Dialog>
  )
}

function SidebarTag({ label, on }: { label: Label; on: boolean }) {
  const { over, handlers } = useDropItems((_, nodes) => void addTag(nodes, label.name))
  return (
    <li {...handlers}>
      <a
        draggable={false}
        href={href(label.name)}
        aria-current={on ? 'page' : undefined}
        className={`flex items-center gap-2 rounded-md py-1.5 pr-2 pl-3 text-sm ${over ? 'bg-accent-soft ring-2 ring-accent ring-inset' : on ? 'bg-accent-soft font-semibold' : 'hover:bg-paper/60'}`}
        title={label.name}
      >
        <span data-tag={label.color} className="tag-dot" />
        <span className="truncate">{label.name}</span>
      </a>
    </li>
  )
}

export function SidebarTags({ current }: { current: string | null }) {
  const all = useLabels()
  if (!all?.length) return null
  return (
    <ul className="max-h-[30vh] shrink-0 overflow-y-auto pl-4" aria-label="Your tags">
      {all.map((t) => (
        <SidebarTag key={t.name} label={t} on={current === t.name} />
      ))}
    </ul>
  )
}

/** Where tags are made, coloured, renamed and deleted. */
export function TagsPage() {
  const all = useLabels()
  const [text, setText] = useState('')
  // another tab or device may have changed them
  useEffect(() => void load(), [])

  async function rename(t: Label) {
    const to = (await ask('Rename tag', { value: t.name, label: 'New name', action: 'Rename' }))?.trim()
    if (!to || to === t.name) return
    try {
      await send('/tags/change', { name: t.name, to })
    } catch (e) {
      if (!(e instanceof ApiError && e.code === 'tag_exists')) return fail(e)
      if (await confirmAsk(`Join “${t.name}” into the tag “${to}”?`, { body: 'Its files get that tag, and this one goes.', action: 'Join' })) send('/tags/change', { name: t.name, to, merge: true }).catch(fail)
    }
  }
  async function destroy(t: Label) {
    if (await confirmAsk(`Delete the tag “${t.name}”?`, { body: 'It comes off every file. The files themselves stay.', action: 'Delete', danger: true })) send('/tags/delete', { name: t.name }).catch(fail)
  }

  return (
    <Page title="Tags">
      <form
        className="flex gap-2 border-b border-line px-4 py-3"
        onSubmit={(e) => {
          e.preventDefault()
          if (text.trim()) send('/tags', { name: text }).then(() => setText(''), fail)
        }}
      >
        <input className="field !py-1.5 !text-sm" placeholder="Name of a new tag" aria-label="Name of a new tag" maxLength={50} value={text} onChange={(e) => setText(e.target.value)} />
        <button className="btn shrink-0" disabled={!text.trim()}>
          Create tag
        </button>
      </form>
      {all?.length === 0 && (
        <Empty icon={TagIcon} title="No tags yet.">
          Make one here, or from the ⋮ menu of any file.
        </Empty>
      )}
      <ul>
        {all?.map((t) => (
          <li key={t.name} className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-line px-4 py-2">
            <span data-tag={t.color} className="tag-dot" />
            <a className="min-w-0 flex-1 basis-32 truncate hover:underline" href={href(t.name)}>
              {t.name}
            </a>
            <span className="flex gap-1" role="radiogroup" aria-label={`Colour of ${t.name}`}>
              {COLORS.map((c) => (
                <button key={c} type="button" role="radio" aria-checked={t.color === c} aria-label={c} title={c} data-tag={c} className="swatch" onClick={() => send('/tags/change', { name: t.name, color: c }).catch(fail)}>
                  {t.color === c && <Check size={13} />}
                </button>
              ))}
            </span>
            <button className="btn" onClick={() => void rename(t)}>
              Rename
            </button>
            <button className="btn-icon text-danger" aria-label={`Delete tag ${t.name}`} onClick={() => void destroy(t)}>
              <Trash2 size={16} />
            </button>
          </li>
        ))}
      </ul>
    </Page>
  )
}
