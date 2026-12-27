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

  const tab = (name: string, label: string, also: string[] = []) => (
    <a href={`#/${name}`} className={`rounded-md px-3 py-1.5 text-sm whitespace-nowrap ${[name, ...also].includes(page) ? 'bg-accent text-white' : 'hover:bg-paper'}`}>
      {label}
    </a>
  )
  return (
    <div className="mx-auto flex h-dvh max-w-5xl flex-col gap-3 p-3">
      <header className="flex flex-wrap items-center gap-1">
        <nav className="flex w-full items-center gap-1 overflow-x-auto md:w-auto">
        <span className="mr-2 hidden text-lg font-semibold sm:inline">Cloudy</span>
        {tab('files', 'Files')}
        {tab('photos', 'Photos')}
        {tab('notes', 'Notes')}
        {tab('private', 'Private')}
        {tab('shared', 'Shared', ['s'])}
        {tab('favourites', 'Favourites', ['tag'])}
        {tab('trash', 'Trash')}
        {tab('inbox', unread ? `Inbox (${unread})` : 'Inbox')}
        {tab('account', 'Account')}
        </nav>
        <form
          className="ml-auto flex-1 md:flex-none"
          role="search"
          onSubmit={(e) => {
            e.preventDefault()
            const q = new FormData(e.currentTarget).get('q')?.toString().trim()
            if (q) location.hash = `#/search/${encodeURIComponent(q)}`
          }}
        >
          <input className="field !py-1 !text-sm md:!w-32 lg:!w-40" type="search" name="q" placeholder="Search" aria-label="Search names and contents" />
        </form>
        <button className="btn whitespace-nowrap" onClick={() => (lockPrivate(), api('/logout', {}).then(refresh))}>
          Sign out
        </button>
      </header>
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
        <Account me={me} refresh={refresh} notice={page === 'sso' ? codeText(rest[0] ?? '') : ''} />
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
    </div>
  )
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
)
