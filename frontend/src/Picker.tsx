import { useEffect, useState } from 'react'
import { ArrowUp } from 'lucide-react'
import { api, errorText, query, type Listing, type Shared } from './api'
import { FileMark } from './FileMark'
import { Dialog } from './ui'

type At = { root: string | null; path: string; name: string }

/** Browse to a folder: one's own, or one shared with write access. */
export function FolderPicker({ title, onPick, onClose, error }: { title: string; onPick: (root: string | null, path: string) => void; onClose: () => void; error: string }) {
  const [at, setAt] = useState<At>({ root: null, path: '', name: 'My files' })
  const [folders, setFolders] = useState<At[]>([])
  const [problem, setProblem] = useState('')

  useEffect(() => {
    let stale = false
    const top = !at.root && !at.path
    Promise.all([api<Listing>(`/files?${query(at.root, at.path)}`), top ? api<Shared[]>('/shared') : Promise.resolve([])]).then(
      ([listing, shared]) => {
        if (stale) return
        setFolders([
          ...listing.entries.filter((n) => n.is_dir).map((n) => ({ root: at.root, path: n.path, name: n.name })),
          ...shared.filter((s) => s.is_dir && s.perms.includes('manage')).map((s) => ({ root: s.root, path: '', name: `${s.name} (shared)` })),
        ])
        setProblem('')
      },
      (e) => !stale && setProblem(errorText(e)),
    )
    return () => {
      stale = true
    }
  }, [at])

  const up = () => {
    const path = at.path.split('/').slice(0, -1).join('/')
    if (!at.path) setAt({ root: null, path: '', name: 'My files' })
    else setAt({ root: at.root, path, name: path.split('/').pop() || (at.root ? 'Shared folder' : 'My files') })
  }

  return (
    <Dialog title={title} onClose={onClose}>
      <div className="mb-2 flex items-center gap-2">
        <button className="btn" onClick={up} disabled={!at.root && !at.path}>
          <ArrowUp size={15} /> Up
        </button>
        <span className="min-w-0 flex-1 truncate font-medium">{at.name}</span>
      </div>
      <ul className="max-h-64 overflow-auto rounded-md border border-line">
        {folders.length === 0 && <li className="p-3 text-sm text-muted">No folders in here.</li>}
        {folders.map((f) => (
          <li key={`${f.root}:${f.path}`}>
            <button className="flex w-full cursor-pointer items-center gap-2 px-3 py-2 text-left hover:bg-paper-2" onClick={() => setAt(f)}>
              <FileMark name={f.name} folder />
              <span className="truncate">{f.name}</span>
            </button>
          </li>
        ))}
      </ul>
      {(problem || error) && <p className="mt-2 text-sm text-danger">{problem || error}</p>}
      <button className="btn-primary mt-3 w-full" onClick={() => onPick(at.root, at.path)}>
        Move here
      </button>
    </Dialog>
  )
}
