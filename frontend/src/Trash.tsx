import { useCallback, useEffect, useState } from 'react'
import { api, fail, size, when, type Trashed } from './api'

export function Trash() {
  const [items, setItems] = useState<Trashed[] | null>(null)
  const load = useCallback(() => void api<Trashed[]>('/trash').then(setItems, fail), [])
  useEffect(load, [load])
  const run = (p: Promise<unknown>) => p.then(load, fail)

  return (
    <div className="min-h-0 flex-1 overflow-auto rounded-xl border border-line bg-paper shadow">
      <h2 className="border-b border-line p-3 font-semibold">Trash</h2>
      {items?.length === 0 && <p className="p-8 text-center text-muted">The trash is empty.</p>}
      <ul>
        {items?.map((t) => (
          <li key={t.id} className="flex flex-wrap items-center gap-3 border-b border-line px-3 py-2">
            <div className="min-w-0 flex-1">
              <div className="truncate">{t.name}</div>
              <div className="truncate text-sm text-muted">
                {t.path} · {size(t.size)} · deleted {when(t.deleted)}
              </div>
            </div>
            <button className="btn" onClick={() => run(api(`/trash/${t.id}/restore`, {}))}>
              Restore
            </button>
            <button className="btn text-red-600" onClick={() => confirm(`Delete “${t.name}” for good?`) && run(api(`/trash/${t.id}`, undefined, 'DELETE'))}>
              Delete for good
            </button>
          </li>
        ))}
      </ul>
    </div>
  )
}
