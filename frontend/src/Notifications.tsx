import { useCallback, useEffect, useRef, useState } from 'react'
import { AtSign, Bell, CheckCheck, Pencil, Trash2, Users, X } from 'lucide-react'
import { api, contentUrl, day, fail, features, hashFor, isDocument } from './api'
import { confirmAsk, tell } from './ui'

type Item = { id: string; kind: string; actor: string; node: string; name: string; is_dir: boolean; root: string | null; path: string; at: number; unread: boolean; trashed?: boolean }
type Data = { unread: number; items: Item[] }

const text: Record<string, (i: Item) => string> = {
  shared: (i) => `shared “${i.name}” with you`,
  mention: (i) => `mentioned you in “${i.name}”`,
  changed: (i) => `${i.trashed ? 'deleted' : 'changed'} your ${i.is_dir ? 'folder' : 'file'} “${i.name}”`,
}
const icons: Record<string, typeof Bell> = { shared: Users, mention: AtSign, changed: Pencil }
const sentence = (i: Item) => `${i.actor} ${(text[i.kind] ?? (() => i.kind))(i)}`
const link = (i: Item) => (i.trashed ? '#/trash' : i.is_dir ? hashFor(i.root, i.path) : features.office && isDocument(i.name) ? `#/edit/${i.node}` : contentUrl(i.root, i.path))

/** The bell and what drops down from it. Looks for news twice a minute, and says when there is some. */
export function Notifications() {
  const [data, setData] = useState<Data>({ unread: 0, items: [] })
  const panel = useRef<HTMLDivElement>(null)
  // unread ones already announced; null until the first look, which announces nothing
  const known = useRef<Set<string> | null>(null)

  const load = useCallback(async () => {
    const d = await api<Data>('/notifications')
    setData(d)
    const unread = d.items.filter((i) => i.unread)
    // the same file shared again keeps its id and moves its time
    const key = (i: Item) => `${i.id} ${i.at}`
    const fresh = known.current ? unread.filter((i) => !known.current!.has(key(i))) : []
    known.current = new Set(unread.map(key))
    for (const i of fresh.slice(0, 3).reverse()) tell(sentence(i))
  }, [])

  useEffect(() => {
    const look = () => document.visibilityState === 'visible' && void load().catch(() => {})
    look()
    const timer = setInterval(look, 30000)
    addEventListener('hashchange', look)
    return () => {
      clearInterval(timer)
      removeEventListener('hashchange', look)
    }
  }, [load])

  const act = (path: string, id?: string) => api(path, id ? { id } : {}).then(load).catch(fail)
  const close = () => panel.current?.hidePopover()

  return (
    <>
      <button type="button" popoverTarget="notifications" className="btn-icon relative" aria-label={data.unread ? `Notifications, ${data.unread} new` : 'Notifications'} title="Notifications">
        <Bell size={18} />
        {data.unread > 0 && <span className="absolute top-0.5 right-0.5 min-w-4 rounded-full bg-accent px-1 text-center text-[10px] leading-4 font-semibold text-white">{data.unread > 99 ? '99+' : data.unread}</span>}
      </button>
      <div
        id="notifications"
        ref={panel}
        popover="auto"
        aria-label="Notifications"
        onToggle={(e) => (e.nativeEvent as ToggleEvent).newState === 'open' && void load().catch(fail)}
        className="fixed top-13 right-2 bottom-auto left-auto m-0 max-h-[70dvh] w-[min(25rem,calc(100vw-1rem))] flex-col overflow-hidden rounded-xl border border-line bg-paper p-0 text-ink shadow-xl [&:popover-open]:flex"
      >
        <div className="flex items-center gap-3 border-b border-line px-3 py-2">
          <h2 className="mr-auto text-sm font-semibold">Notifications</h2>
          {data.unread > 0 && (
            <button type="button" className="flex cursor-pointer items-center gap-1 text-xs text-accent hover:underline" onClick={() => void act('/notifications/read')}>
              <CheckCheck size={14} aria-hidden /> Mark all read
            </button>
          )}
          {data.items.length > 0 && (
            <button
              type="button"
              className="flex cursor-pointer items-center gap-1 text-xs text-muted hover:text-danger hover:underline"
              onClick={async () => {
                close()
                if (await confirmAsk('Clear all notifications?', { body: 'The files themselves are not touched.', action: 'Clear all', danger: true })) await act('/notifications/clear')
              }}
            >
              <Trash2 size={13} aria-hidden /> Clear all
            </button>
          )}
        </div>
        <ul className="min-h-0 flex-1 overflow-y-auto">
          {data.items.length === 0 && <li className="p-6 text-center text-sm text-muted">Nothing new. Shares, mentions and changes to your files show up here.</li>}
          {data.items.map((i) => {
            const Icon = icons[i.kind] ?? Bell
            return (
              <li key={i.id} className={`flex items-start border-b border-line last:border-0 ${i.unread ? 'bg-accent-soft' : ''}`}>
                <a
                  className="flex min-w-0 flex-1 gap-2.5 py-2.5 pl-3 text-sm hover:underline"
                  href={link(i)}
                  onClick={() => {
                    close()
                    if (i.unread) void act('/notifications/read', i.id)
                  }}
                >
                  <Icon size={16} aria-hidden className="mt-0.5 shrink-0 text-muted" />
                  <span className="min-w-0">
                    <span className={`block [overflow-wrap:anywhere] ${i.unread ? 'font-medium' : ''}`}>{sentence(i)}</span>
                    <span className="block text-xs text-muted">{day(i.at)}</span>
                  </span>
                </a>
                <button type="button" className="btn-icon m-1 shrink-0" aria-label={`Dismiss: ${sentence(i)}`} title="Dismiss" onClick={() => void act('/notifications/clear', i.id)}>
                  <X size={14} />
                </button>
              </li>
            )
          })}
        </ul>
      </div>
    </>
  )
}
