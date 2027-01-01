import { Bell, ChevronDown, Clock, Ellipsis, Files as FilesIcon, Image, Lock, LogOut, NotebookPen, Search as SearchIcon, ShieldCheck, Star, Tag, Trash2, UserCog, Users, type LucideIcon, Video } from 'lucide-react'
import { Fragment, lazy, StrictMode, Suspense, useCallback, useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { Admin } from './Admin'
import { Profile } from './Profile'
import { GlimpseLayer } from './Glimpse'
import { Avatar, shownName } from './Avatar'
import { api, codeText, fail, features, hashFor, type Me, type Shared, type SignInOptions, applyTheme } from './api'
import { ignoreStrayFiles, MOVED, useDrop, useDropItems } from './dnd'
import { Editor } from './Editor'
import { Inbox, type Notifications } from './Inbox'
import { ChoosePassword, ConfirmEmail, ResetPassword, SignIn } from './Auth'
import { Files, remove } from './Files'
import { FolderTree } from './FolderTree'
import { MenuEntry, useMenuOrder } from './menu'
import { Notes } from './Notes'
import { lockPrivate, Private } from './Private'
import { Search } from './Find'
import { Gallery } from './Gallery'
import './index.css'
import { stopUploads, UploadTray } from './uploads'
import { Menu, Messages, tell } from './ui'
import { Items } from './Lists'
import { Public } from './Public'
import { SidebarTags, TagsPage } from './tags'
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

const PLACES: Place[] = [
  { name: 'files', label: 'Files', icon: FilesIcon, also: [''] },
  { name: 'recent', label: 'Recent', icon: Clock },
  { name: 'shared', label: 'Shared', icon: Users, also: ['s'] },
  { name: 'photos', label: 'Photos', icon: Image },
  { name: 'videos', label: 'Videos', icon: Video },
  { name: 'notes', label: 'Notes', icon: NotebookPen },
  { name: 'favourites', label: 'Favourites', icon: Star },
  { name: 'tags', label: 'Tags', icon: Tag, also: ['tag'] },
  { name: 'private', label: 'Private', icon: Lock },
  { name: 'trash', label: 'Trash', icon: Trash2 },
]

/** Whether a list in the menu is folded out, remembered by this browser. */
function useShown(key: string) {
  const [shown, setShown] = useState(() => localStorage.getItem(key) !== 'hidden')
  const toggle = () => {
    localStorage.setItem(key, shown ? 'hidden' : 'shown')
    setShown(!shown)
  }
  return [shown, toggle] as const
}

/** The arrow at the end of a menu entry that has a list under it. */
function Fold({ shown, what, onClick }: { shown: boolean; what: string; onClick: () => void }) {
  return (
    <button className="absolute top-1/2 right-1 flex size-7 -translate-y-1/2 cursor-pointer items-center justify-center rounded text-muted hover:text-ink" aria-expanded={shown} aria-label={what} title={shown ? `Hide the ${what.toLowerCase()}` : `Show the ${what.toLowerCase()}`} onClick={onClick}>
      <ChevronDown size={16} className={shown ? '' : '-rotate-90'} />
    </button>
  )
}

function App() {
  const [me, setMe] = useState<Me | null>(null)
  const [state, setState] = useState<'loading' | 'setup' | 'out' | 'in'>('loading')
  const [options, setOptions] = useState<SignInOptions>({ needed: false, signup: false, password: true, passkeys: false, invites: true, reset: false, providers: [] })
  const { page, rest } = useHash()

  const refresh = useCallback(async () => {
    try {
      const me = await api<Me>('/me')
      features.office = me.office
      features.videoConvert = me.video_convert
      setMe(me)
      applyTheme(me.theme)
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
  const top = useDrop(null, '', 'My files')
  const photos = useDrop(null, 'Photos', 'Photos')
  const videos = useDrop(null, 'Videos', 'Videos')
  const notes = useDrop(null, 'Notes', 'Notes')
  const bin = useDropItems((root, nodes) => {
    // the folder being looked at may be the one that goes
    for (const n of nodes) {
      const was = hashFor(root, n.path)
      if (location.hash === was || location.hash.startsWith(`${was}/`)) location.hash = hashFor(root, n.path.split('/').slice(0, -1).join('/'))
    }
    void remove(root, nodes, () => dispatchEvent(new Event(MOVED)))
  })
  const star = useDropItems((_, nodes) => {
    void Promise.all(nodes.map((n) => api(`/nodes/${n.id}/mark`, { favourite: true }))).then(() => {
      dispatchEvent(new Event(MOVED))
      tell(`Added ${nodes.length === 1 ? `“${nodes[0]!.name}”` : `${nodes.length} items`} to favourites.`)
    }, fail)
  })
  const { shown: places, place } = useMenuOrder(PLACES)
  const [tree, toggleTree] = useShown('folder-tree')
  const [tagList, toggleTags] = useShown('tag-list')

  if (page === 'link') return <Public token={rest[0] ?? ''} />
  // from an email: they work signed in or not
  if (page === 'reset') return <ResetPassword token={rest[0] ?? ''} />
  if (page === 'confirm') return <ConfirmEmail key={rest[0]} token={rest[0] ?? ''} />
  if (state === 'loading') return null
  if (state !== 'in' || !me) return <SignIn setup={state === 'setup'} options={options} invite={page === 'invite' ? (rest[0] ?? '') : ''} failed={page === 'sso' ? codeText(rest[0] ?? '') : ''} onDone={refresh} />
  if (me.must_change) return <ChoosePassword onDone={refresh} onSignOut={() => void api('/logout', {}).then(refresh)} />

  // the page these were on before Profile and Admin
  if (page === 'account') location.hash = ['people', 'server', 'log'].includes(rest[0] ?? '') ? '#/admin' : `#/profile/${rest[0] === 'apps' ? 'devices' : (rest[0] ?? '')}`
  if (page === 'files' && rest[0] === 'Private.encrypted') location.hash = '#/private'
  if (page === 'edit') return <Editor node={rest[0] ?? ''} />
  if (page === 'pdf')
    return (
      <Suspense fallback={<p className="p-6">Loading…</p>}>
        <PdfTools key={rest[0]} id={rest[0] ?? ''} />
      </Suspense>
    )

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
            className="flex size-8 cursor-pointer items-center justify-center rounded-full"
            items={[
              { label: `${shownName(me)}: profile`, icon: UserCog, href: '#/profile' },
              me.is_admin && { label: 'Admin', icon: ShieldCheck, href: '#/admin' },
              { label: 'Sign out', icon: LogOut, onSelect: signOut },
            ]}
          >
            <Avatar person={me} size={32} />
          </Menu>
        </div>
      </header>
      <div className="flex min-h-0 flex-1">
        <nav className="hidden w-56 shrink-0 flex-col gap-0.5 overflow-y-auto p-3 md:flex" aria-label="Places">
          {places.map((p) => {
            const link = <PlaceLink place={p} on={here(p)} className={`flex shrink-0 items-center gap-3 rounded-md px-3 py-2 text-sm ${here(p) ? 'bg-paper font-semibold text-accent shadow' : 'hover:bg-paper/60'}`} />
            const drop = p.name === 'files' ? top : p.name === 'photos' ? photos : p.name === 'videos' ? videos : p.name === 'notes' ? notes : p.name === 'trash' ? bin : p.name === 'favourites' ? star : null
            return (
              <Fragment key={p.name}>
                <MenuEntry name={p.name} names={places.map((x) => x.name)} place={place} drop={drop}>
                  {link}
                  {p.name === 'files' && <Fold shown={tree} what="Folder tree" onClick={toggleTree} />}
                  {p.name === 'tags' && <Fold shown={tagList} what="Tag list" onClick={toggleTags} />}
                </MenuEntry>
                {p.name === 'tags' && tagList && <SidebarTags current={page === 'tag' ? (rest[0] ?? '') : null} />}
                {p.name === 'files' && tree && (
                  <div className="max-h-[45vh] shrink-0 overflow-y-auto pl-2">
                    <FolderTree current={page === 'files' ? rest.filter(Boolean).join('/') : null} />
                  </div>
                )}
              </Fragment>
            )
          })}
        </nav>
        <main className="mx-auto flex min-h-0 w-full max-w-6xl min-w-0 flex-1 flex-col gap-3 p-2 md:py-3 md:pr-4 md:pl-0">
      {page === 'private' ? (
        <Private me={me} />
      ) : page === 'notes' ? (
        <Notes id={rest[0] ?? ''} />
      ) : page === 'photos' || page === 'videos' ? (
        <Gallery key={page} kind={page} />
      ) : page === 'search' ? (
        <Search text={rest.join('/')} />
      ) : page === 'inbox' ? (
        <Inbox onRead={read} />
      ) : page === 'trash' ? (
        <Trash />
      ) : page === 'profile' || page === 'sso' ? (
        <Profile me={me} refresh={refresh} section={page === 'sso' ? (rest[0] === 'import_started' ? 'import' : 'security') : (rest[0] ?? '')} notice={page === 'sso' ? codeText(rest[0] ?? '') : ''} />
      ) : page === 'admin' && me.is_admin ? (
        <Admin me={me} section={rest[0] ?? ''} />
      ) : page === 'shared' ? (
        <Items title="Shared with me" url="/shared" empty="Nothing has been shared with you." />
      ) : page === 'favourites' ? (
        <Items title="Favourites" url="/marked" empty="No favourites yet." />
      ) : page === 'recent' ? (
        <Items title="Recent" url="/recent" empty="Nothing yet." />
      ) : page === 'tags' ? (
        <TagsPage />
      ) : page === 'tag' ? (
        <Items title={`Tagged “${rest[0]}”`} url={`/marked?tag=${encodeURIComponent(rest[0] ?? '')}`} empty="Nothing has this tag." tag={rest[0] ?? ''} />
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

ignoreStrayFiles()
createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
    <Messages />
        <GlimpseLayer />
  </StrictMode>,
)
