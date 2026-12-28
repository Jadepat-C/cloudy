import { useCallback, useEffect, useState } from 'react'
import { RotateCcw, Trash2 } from 'lucide-react'
import { api, day, fail, size, type Trashed } from './api'
import { MOVED } from './dnd'
import { FileMark } from './FileMark'
import { confirmAsk, Empty, Menu, Page } from './ui'

export function Trash() {
  const [items, setItems] = useState<Trashed[] | null>(null)
  const load = useCallback(() => void api<Trashed[]>('/trash').then(setItems, fail), [])
  useEffect(load, [load])
  useEffect(() => {
    addEventListener(MOVED, load)
    return () => removeEventListener(MOVED, load)
  }, [load])
  const run = (p: Promise<unknown>) => p.then(load, fail)

  const destroy = async (t: Trashed) => {
    if (await confirmAsk(`Delete “${t.name}” for good?`, { body: 'This also removes its earlier versions. It can’t be undone.', action: 'Delete for good', danger: true })) run(api(`/trash/${t.id}`, undefined, 'DELETE'))
  }

  return (
    <Page title="Trash">
      {items?.length === 0 && (
        <Empty icon={Trash2} title="The trash is empty.">
          Deleted files wait here, so they can be put back.
        </Empty>
      )}
      <ul>
        {items?.map((t) => (
          <li key={t.id} data-context className="flex flex-wrap items-center gap-3 border-b border-line px-4 py-2">
            <Menu
              label={`Actions for ${t.name}`}
              className="hidden"
              items={[
                { label: 'Restore', icon: RotateCcw, onSelect: () => void run(api(`/trash/${t.id}/restore`, {})) },
                t.purge && { label: 'Delete for good', icon: Trash2, danger: true, onSelect: () => void destroy(t) },
              ]}
            />
            <FileMark name={t.name} folder={t.is_dir} />
            <div className="min-w-0 flex-1 basis-48">
              <div className="truncate">{t.name}</div>
              <div className="truncate text-sm text-muted">
                Was in {t.path.split('/').slice(1, -1).join(' / ') || 'the top folder'}, deleted {day(t.deleted)}, {size(t.size)}
              </div>
            </div>
            <button className="btn" onClick={() => run(api(`/trash/${t.id}/restore`, {}))}>
              Restore
            </button>
            {t.purge && (
              <button className="btn text-danger" onClick={() => destroy(t)}>
                Delete for good
              </button>
            )}
          </li>
        ))}
      </ul>
    </Page>
  )
}
