import { Bell, Ellipsis, Files as FilesIcon, Image, Lock, LogOut, NotebookPen, Search as SearchIcon, Star, Trash2, UserCog, Users, type LucideIcon } from 'lucide-react'
import { lazy, StrictMode, Suspense, useCallback, useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { Account } from './Account'
import { api, codeText, features, type Me, type Shared, type SignInOptions } from './api'
import { Editor } from './Editor'
import { Inbox, type Notifications } from './Inbox'
import { SignIn } from './Auth'
import { Files } from './Files'
import { Notes } from './Notes'
import { lockPrivate, Private } from './Private'
import { Photos, Search } from './Find'
import './index.css'
import { stopUploads, UploadTray } from './uploads'
import { Menu, Messages } from './ui'
import { Items } from './Lists'
import { Public } from './Public'
import { Trash } from './Trash'

// loaded only when a PDF is being changed
const PdfTools = lazy(() => import('./PdfTools'))

// the address holds the place: #/files/a/b, #/s/<id>/a, #/shared, #/trash, #/link/<token>
function useHash() {
  const [hash, setHash] = useState(location.hash)
  useEffect(() => {
    const on = () => setHash(location.hash)
    addEventListener('hashchange', on)
    return () => removeEventListener('hashchange', on)
  }, [])
  const [page, ...rest] = hash.replace(/^#\/?/, '').split('/')
  return { page: page || 'files', rest: rest.map(decodeURIComponent) }
}

/** The name of a shared item, for the top of its listing. */
function SharedFiles({ root, dir }: { root: string; dir: string }) {
  const [name, setName] = useState('Shared')
  useEffect(() => void api<Shared[]>('/shared').then((l) => setName(l.find((s) => s.id === root)?.name ?? 'Shared'), () => {}), [root])
  return <Files root={root} dir={dir} title={name} />
}

function App() {
  const [me, setMe] = useState<Me | null>(null)
  const [state, setState] = useState<'loading' | 'setup' | 'out' | 'in'>('loading')
  const [options, setOptions] = useState<SignInOptions>({ needed: false, signup: false, password: true, passkeys: false, invites: true, providers: [] })
  const { page, rest } = useHash()

  const refresh = useCallback(async () => {
    try {
      const me = await api<Me>('/me')
      features.office = me.office
      features.videoConvert = me.video_convert
      setMe(me)
      setState('in')
    } catch {
      const s = await api<SignInOptions>('/setup').catch(() => null)
      if (s) setOptions(s)
      setState(s?.needed ? 'setup' : 'out')
    }
  }, [])

  useEffect(() => {
    if (page === 'link') return
    refresh()
    addEventListener('cloudy:signed-out', refresh)
    return () => removeEventListener('cloudy:signed-out', refresh)
  }, [refresh, page === 'link'])

  const [unread, setUnread] = useState(0)
  const count = useCallback(() => void api<Notifications>('/notifications').then((n) => setUnread(n.unread), () => {}), [])
  useEffect(() => {
    if (state !== 'in') return
    count()
    const timer = setInterval(() => document.visibilityState === 'visible' && count(), 30000)
    return () => clearInterval(timer)
  }, [state, count, page])
  const read = useCallback(() => setUnread(0), [])

  if (page === 'link') return <Public token={rest[0] ?? ''} />
  if (state === 'loading') return null
  if (state !== 'in' || !me) return <SignIn setup={state === 'setup'} options={options} invite={page === 'invite' ? (rest[0] ?? '') : ''} failed={page === 'sso' ? codeText(rest[0] ?? '') : ''} onDone={refresh} />

  if (page === 'files' && rest[0] === 'Private.encrypted') location.hash = '#/private'
  if (page === 'edit') return <Editor node={rest[0] ?? ''} />
  if (page === 'pdf')
    return (
      <Suspense fallback={<p className="p-6">Loading…</p>}>
        <PdfTools key={rest[0]} id={rest[0] ?? ''} />
      </Suspense>
    )

  const places: Place[] = [
    { name: 'files', label: 'Files', icon: FilesIcon, also: [''] },
    { name: 'shared', label: 'Shared', icon: Users, also: ['s'] },
    { name: 'photos', label: 'Photos', icon: Image },
    { name: 'notes', label: 'Notes', icon: NotebookPen },
    { name: 'favourites', label: 'Favourites', icon: Star, also: ['tag'] },
    { name: 'private', label: 'Private', icon: Lock },
    { name: 'trash', label: 'Trash', icon: Trash2 },
  ]
  const here = (p: Place) => p.name === page || !!p.also?.includes(page)
  const signOut = () => {
    lockPrivate()
    stopUploads()
    api('/logout', {}).then(refresh)
  }
  return (
    <div className="flex h-dvh flex-col">
      <header className="flex h-14 shrink-0 items-center gap-2 border-b border-line bg-paper px-3 md:grid md:grid-cols-[1fr_minmax(0,30rem)_1fr] md:px-4">
        <a href="#/files" className="flex items-center gap-2 text-lg font-semibold">
          <img src="/icon.svg" alt="" className="size-7 rounded-md" />
          <span className="hidden sm:inline">Cloudy</span>
        </a>
        <form
          className="relative min-w-0 flex-1"
          role="search"
          onSubmit={(e) => {
            e.preventDefault()
            const q = new FormData(e.currentTarget).get('q')?.toString().trim()
            if (q) location.hash = `#/search/${encodeURIComponent(q)}`
          }}
        >
          <SearchIcon size={16} className="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-muted" />
          <input className="field !bg-paper-2 !py-1.5 !pl-9 !text-sm" type="search" name="q" placeholder="Search names and contents" aria-label="Search names and contents" />
        </form>
        <div className="flex items-center justify-end gap-1">
          <a href="#/inbox" className={`btn-icon relative ${page === 'inbox' ? '!bg-accent-soft !text-ink' : ''}`} aria-label={unread ? `Inbox, ${unread} new` : 'Inbox'} title="Inbox">
            <Bell size={18} />
            {unread > 0 && <span className="absolute top-0.5 right-0.5 min-w-4 rounded-full bg-accent px-1 text-center text-[10px] leading-4 font-semibold text-white">{unread}</span>}
          </a>
          <Menu
            label="Your account"
            className="flex size-8 cursor-pointer items-center justify-center rounded-full bg-accent text-sm font-semibold text-white"
            items={[
              { label: 'Account and settings', icon: UserCog, href: '#/account' },
              { label: 'Sign out', icon: LogOut, onSelect: signOut },
            ]}
          >
            {me.username.slice(0, 2).toUpperCase()}
          </Menu>
        </div>
      </header>
      <div className="flex min-h-0 flex-1">
        <nav className="hidden w-48 shrink-0 flex-col gap-0.5 p-3 md:flex" aria-label="Places">
          {places.map((p) => (
            <PlaceLink key={p.name} place={p} on={here(p)} className={`flex items-center gap-3 rounded-md px-3 py-2 text-sm ${here(p) ? 'bg-paper font-semibold text-accent shadow' : 'hover:bg-paper/60'} ${p.name === 'private' ? 'mt-3' : ''}`} />
          ))}
        </nav>
        <main className="mx-auto flex min-h-0 w-full max-w-6xl min-w-0 flex-1 flex-col gap-3 p-2 md:py-3 md:pr-4 md:pl-0">
      {page === 'private' ? (
        <Private me={me} />
      ) : page === 'notes' ? (
        <Notes id={rest[0] ?? ''} />
      ) : page === 'photos' ? (
        <Photos />
      ) : page === 'search' ? (
        <Search text={rest.join('/')} />
      ) : page === 'inbox' ? (
        <Inbox onRead={read} />
      ) : page === 'trash' ? (
        <Trash />
      ) : page === 'account' || page === 'sso' ? (
        <Account me={me} refresh={refresh} section={page === 'sso' ? (rest[0] === 'import_started' ? 'apps' : 'security') : (rest[0] ?? '')} notice={page === 'sso' ? codeText(rest[0] ?? '') : ''} />
      ) : page === 'shared' ? (
        <Items title="Shared with me" url="/shared" empty="Nothing has been shared with you." />
      ) : page === 'favourites' ? (
        <Items title="Favourites" url="/marked" empty="No favourites yet." />
      ) : page === 'tag' ? (
        <Items title={`Tagged “${rest[0]}”`} url={`/marked?tag=${encodeURIComponent(rest[0] ?? '')}`} empty="Nothing has this tag." />
      ) : page === 's' ? (
        <SharedFiles root={rest[0]} dir={rest.slice(1).filter(Boolean).join('/')} />
      ) : (
        <Files root={null} dir={page === 'files' ? rest.filter(Boolean).join('/') : ''} title="My files" />
      )}
        </main>
      </div>
      <nav className="flex shrink-0 border-t border-line bg-paper pb-[env(safe-area-inset-bottom)] md:hidden" aria-label="Places">
        {places.slice(0, 4).map((p) => (
          <PlaceLink key={p.name} place={p} on={here(p)} className={`flex flex-1 flex-col items-center gap-0.5 py-2 text-xs ${here(p) ? 'font-semibold text-accent' : 'text-muted'}`} />
        ))}
        <Menu label="More places" className={`flex flex-1 cursor-pointer flex-col items-center gap-0.5 py-2 text-xs ${places.slice(4).some(here) ? 'font-semibold text-accent' : 'text-muted'}`} items={places.slice(4).map((p) => ({ label: p.label, icon: p.icon, href: `#/${p.name}` }))}>
          <Ellipsis size={20} />
          More
        </Menu>
      </nav>
      <UploadTray />
    </div>
  )
}

type Place = { name: string; label: string; icon: LucideIcon; also?: string[] }

function PlaceLink({ place, on, className }: { place: Place; on: boolean; className: string }) {
  const Icon = place.icon
  return (
    <a href={`#/${place.name}`} className={className} aria-current={on ? 'page' : undefined}>
      <Icon size={18} />
      {place.label}
    </a>
  )
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
    <Messages />
  </StrictMode>,
)
