import { useEffect, useState } from 'react'
import { api, errorText } from './api'

type Opened = { script: string; name: string; config: Record<string, unknown> }
type DocEditor = { destroyEditor: () => void; setUsers: (u: object) => void }
type Events = { data: { c?: string; emails?: string[] } }
declare global {
  interface Window {
    DocsAPI?: { DocEditor: new (id: string, config: object) => DocEditor }
  }
}

const scripts = new Map<string, Promise<void>>()
function load(src: string) {
  let p = scripts.get(src)
  if (!p) {
    p = new Promise<void>((resolve, reject) => {
      const s = document.createElement('script')
      s.src = src
      s.onload = () => resolve()
      s.onerror = () => {
        scripts.delete(src)
        s.remove()
        reject(new Error('unreachable'))
      }
      document.head.append(s)
    })
    scripts.set(src, p)
  }
  return p
}

/** A document in the OnlyOffice editor, filling the window. */
/** `link` is the address that opens it for a visitor of a public link, who has no account to mention anyone with. */
export function Editor({ node, link, onBack }: { node?: string; link?: string; onBack?: () => void }) {
  const [name, setName] = useState('')
  const [error, setError] = useState('')
  useEffect(() => {
    let editor: DocEditor | undefined
    let gone = false
    // the editor replaces the element it is given, so it gets one React doesn't manage
    const host = document.getElementById('editor-host')!
    ;(async () => {
      const opened = await api<Opened>(link ?? `/office/${node}`)
      if (gone) return
      setName(opened.name)
      document.title = `${opened.name} – Cloudy`
      await load(opened.script).catch(() => {
        throw new Error('The document server could not be reached.')
      })
      if (gone || !window.DocsAPI) return
      const el = document.createElement('div')
      el.id = 'editor'
      host.replaceChildren(el)
      const commenting = !link && (opened.config.editorConfig as { mode: string }).mode === 'edit'
      editor = new window.DocsAPI.DocEditor('editor', {
        ...opened.config,
        width: '100%',
        height: '100%',
        events: commenting
          ? {
              onRequestUsers: (e: Events) =>
                api<object[]>(`/office/${node}/users`).then((users) => editor?.setUsers({ c: e.data.c, users }), () => {}),
              onRequestSendNotify: (e: Events) => api(`/office/${node}/mention`, { emails: e.data.emails ?? [] }).catch(() => {}),
            }
          : {},
      })
    })().catch((e) => setError(e instanceof Error && e.message.startsWith('The ') ? e.message : errorText(e)))
    return () => {
      gone = true
      editor?.destroyEditor()
      host.replaceChildren()
      document.title = 'Cloudy'
    }
  }, [node, link])

  return (
    <div className="flex h-dvh flex-col">
      <div className="flex items-center gap-3 border-b border-line bg-paper px-3 py-1.5">
        <button className="btn" onClick={onBack ?? (() => (history.length > 1 ? history.back() : (location.hash = '#/files')))}>
          ← Back
        </button>
        <span className="truncate text-sm">{name}</span>
      </div>
      {error && <p className="p-4 text-danger">{error}</p>}
      <div id="editor-host" className="min-h-0 flex-1" />
    </div>
  )
}
