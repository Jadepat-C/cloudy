import { useCallback, useEffect, useState } from 'react'
import { RotateCcw, Trash2 } from 'lucide-react'
import { api, day, fail, size, type Trashed } from './api'
import { MOVED } from './dnd'
import { FileMark } from './FileMark'
import { confirmAsk, Empty, Menu, Page, tell } from './ui'

export function Trash() {
  const [items, setItems] = useState<Trashed[] | null>(null)
  const [chosen, setChosen] = useState(new Set<string>())
  const [busy, setBusy] = useState(false)
  const load = useCallback(() => void api<Trashed[]>('/trash').then(setItems, fail), [])
  useEffect(load, [load])
  useEffect(() => {
    addEventListener(MOVED, load)
    return () => removeEventListener(MOVED, load)
  }, [load])

  const all = items ?? []
  const selected = all.filter((t) => chosen.has(t.id))
  const purgeable = all.filter((t) => t.purge)
  const toggle = (id: string) =>
    setChosen((c) => {
      const next = new Set(c)
      if (!next.delete(id)) next.add(id)
      return next
    })

  /** One after another; what fails stays in the list, and the first reason is shown. */
  const each = async (list: Trashed[], one: (t: Trashed) => Promise<unknown>) => {
    setBusy(true)
    let failed: unknown
    for (const t of list) await one(t).catch((e) => (failed ??= e))
    setChosen(new Set())
    setBusy(false)
    load()
    if (failed) fail(failed)
  }
  const restore = (list: Trashed[]) => each(list, (t) => api(`/trash/${t.id}/restore`, {}))

  const destroy = async (list: Trashed[]) => {
    const one = list.length === 1
    if (await confirmAsk(one ? `Delete “${list[0]!.name}” for good?` : `Delete ${list.length} items for good?`, { body: 'This also removes earlier versions. It can’t be undone.', action: 'Delete for good', danger: true }))
      await each(list, (t) => api(`/trash/${t.id}`, undefined, 'DELETE'))
  }

  const empty = async () => {
    const some = purgeable.length === all.length ? `All ${all.length === 1 ? 'of it' : `${all.length} items`}` : `${purgeable.length} of the ${all.length} items (the rest belong to others)`
    if (!(await confirmAsk('Empty the trash?', { body: `${some}, with their earlier versions, are deleted for good. It can’t be undone.`, action: 'Empty trash', danger: true }))) return
    setBusy(true)
    try {
      const r = await api<{ removed: number }>('/trash/empty', {})
      tell(r.removed === 1 ? 'Deleted 1 item.' : `Deleted ${r.removed} items.`)
    } catch (e) {
      fail(e)
    }
    setChosen(new Set())
    setBusy(false)
    load()
  }

  return (
    <Page title="Trash">
      {items?.length === 0 && (
        <Empty icon={Trash2} title="The trash is empty.">
          Deleted files wait here, so they can be put back.
        </Empty>
      )}
      {all.length > 0 && (
        <div className="flex flex-wrap items-center gap-3 border-b border-line px-4 py-2 text-sm">
          <input
            type="checkbox"
            className="size-4"
            aria-label="Select all"
            checked={selected.length === all.length}
            ref={(box) => {
              if (box) box.indeterminate = selected.length > 0 && selected.length < all.length
            }}
            onChange={() => setChosen(new Set(selected.length === all.length ? [] : all.map((t) => t.id)))}
          />
          <span className="flex-1 font-medium">{selected.length > 0 ? `${selected.length} selected` : all.length === 1 ? '1 item' : `${all.length} items`}</span>
          {selected.length > 0 ? (
            <>
              <button className="btn !py-1" disabled={busy} onClick={() => void restore(selected)}>
                <RotateCcw size={14} aria-hidden /> Restore
              </button>
              {selected.every((t) => t.purge) && (
                <button className="btn !py-1 text-danger" disabled={busy} onClick={() => void destroy(selected)}>
                  Delete for good
                </button>
              )}
            </>
          ) : (
            purgeable.length > 0 && (
              <button className="btn !py-1 text-danger" disabled={busy} onClick={() => void empty()}>
                <Trash2 size={14} aria-hidden /> Empty trash
              </button>
            )
          )}
        </div>
      )}
      <ul>
        {items?.map((t) => (
          <li key={t.id} data-context className={`flex flex-wrap items-center gap-3 border-b border-line px-4 py-2 ${chosen.has(t.id) ? 'bg-accent-soft' : ''}`}>
            <Menu
              label={`Actions for ${t.name}`}
              className="hidden"
              items={[
                { label: 'Restore', icon: RotateCcw, onSelect: () => void restore([t]) },
                t.purge && { label: 'Delete for good', icon: Trash2, danger: true, onSelect: () => void destroy([t]) },
              ]}
            />
            <input type="checkbox" className="size-4 shrink-0" aria-label={`Select ${t.name}`} checked={chosen.has(t.id)} onChange={() => toggle(t.id)} />
            <FileMark name={t.name} folder={t.is_dir} />
            <div className="min-w-0 flex-1 basis-40">
              <div className="truncate">{t.name}</div>
              <div className="truncate text-sm text-muted">
                Was in {t.path.split('/').slice(1, -1).join(' / ') || 'the top folder'}, deleted {day(t.deleted)}, {size(t.size)}
              </div>
            </div>
            <button className="btn" disabled={busy} onClick={() => void restore([t])}>
              Restore
            </button>
            {t.purge && (
              <button className="btn text-danger" disabled={busy} onClick={() => void destroy([t])}>
                Delete for good
              </button>
            )}
          </li>
        ))}
      </ul>
    </Page>
  )
}
