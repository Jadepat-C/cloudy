import type { PDFDocumentProxy } from 'pdfjs-dist'
import { lazy, Suspense, useEffect, useRef, useState } from 'react'
import { beside, type Resolve } from './md/images'
import { Sharing } from './Sharing'
import { api, contentUrl, fail, features, fileKind, handheld, isDocument, thumbUrl, type Node } from './api'

/** One file to look at, and where it is. */
export type Seen = Node & { root: string | null; download: boolean }

/** A file shown in place. `around` lets the arrow keys walk through its neighbours. */
export function Viewer({ file, around = [], onClose }: { file: Seen; around?: Seen[]; onClose: () => void }) {
  const [current, setCurrent] = useState(file)
  const ref = useRef<HTMLDialogElement>(null)
  const [sharing, setSharing] = useState(false)
  const at = around.findIndex((f) => f.id === current.id)
  const step = (by: number) => {
    const next = around[at + by]
    if (next) setCurrent(next)
  }
  useEffect(() => {
    if (!ref.current?.open) ref.current?.showModal()
  }, [])
  return (
    <>
    <dialog
      ref={ref}
      onClose={onClose}
      onKeyDown={(e) => {
        if (e.target instanceof HTMLMediaElement) return
        if (e.key === 'ArrowLeft') step(-1)
        if (e.key === 'ArrowRight') step(1)
      }}
      className="m-0 flex h-dvh max-h-none w-screen max-w-none flex-col bg-paper p-0"
    >
      <div className="flex items-center gap-2 border-b border-line p-2">
        <h2 className="min-w-0 flex-1 truncate font-semibold">{current.name}</h2>
        {around.length > 1 && (
          <>
            <button className="btn" aria-label="Previous" disabled={at <= 0} onClick={() => step(-1)}>
              ‹
            </button>
            <button className="btn" aria-label="Next" disabled={at >= around.length - 1} onClick={() => step(1)}>
              ›
            </button>
          </>
        )}
        {features.office && isDocument(current.name) && !(handheld() && current.download && fileKind(current.name) === 'pdf') && (
          <a className="btn" href={`#/edit/${current.id}`}>
            {current.download && fileKind(current.name) === 'pdf' ? 'Edit PDF' : 'Open in editor'}
          </a>
        )}
        {/* the editor has no joining or splitting; without an editor this is also where a PDF is changed */}
        {current.download && fileKind(current.name) === 'pdf' && (
          <a className="btn" href={`#/pdf/${current.id}`}>
            {features.office && !handheld() ? 'Join or extract pages' : 'Sign or change'}
          </a>
        )}
        {current.download && (
          <a className="btn" href={contentUrl(current.root, current.path)} download>
            Download
          </a>
        )}
        {/* only one's own: for what others shared, the lists know whether it may be passed on */}
        {current.root === null && (
          <button className="btn" onClick={() => setSharing(true)}>
            Share
          </button>
        )}
        <button className="btn" onClick={() => ref.current?.close()}>
          Close
        </button>
      </div>
      <div className="min-h-0 flex-1 overflow-auto">
        <Content key={current.id} file={current} />
      </div>
    </dialog>
    {/* beside the viewer, not inside it, so that its keys and closing are its own */}
    {sharing && <Sharing node={current} onClose={() => setSharing(false)} />}
    </>
  )
}

const middle = 'flex h-full items-center justify-center p-4'
const Note = ({ children }: { children: string }) => <p className={`${middle} text-center text-muted`}>{children}</p>

function Content({ file }: { file: Seen }) {
  const [broken, setBroken] = useState(false)
  const kind = fileKind(file.name)
  const url = contentUrl(file.root, file.path)
  // the server's reduced copy: works for formats browsers can't show, and for people who may only view
  if (kind === 'image' || ((kind === 'raw' || !file.download) && file.thumb)) {
    const source = file.thumb ? thumbUrl(file, true) : url
    if (broken || (!file.thumb && !file.download)) return <Note>No preview yet. Try again in a moment.</Note>
    return (
      <div className={middle}>
        <img className="max-h-full max-w-full object-contain" src={source} alt={file.name} onError={() => setBroken(true)} />
      </div>
    )
  }
  if (!file.download) return <Note>You may see this file but not open it.</Note>
  if (kind === 'video' || kind === 'audio') {
    const Player = kind
    if (broken && kind === 'video' && features.videoConvert) return <Converted file={file} />
    if (broken) return <Note>This browser can't play this format. Download it to play it.</Note>
    return (
      <div className={middle}>
        <Player
          className="max-h-full max-w-full"
          controls
          autoPlay
          src={url}
          onError={() => setBroken(true)}
          // the sound may play while the picture's format is unknown, without any error
          onLoadedMetadata={(e) => file.thumb && e.currentTarget instanceof HTMLVideoElement && !e.currentTarget.videoWidth && setBroken(true)}
        />
      </div>
    )
  }
  if (kind === 'pdf') return <Pdf url={url} />
  if (kind === 'text') return <Text url={url} markdown={/\.(md|markdown)$/i.test(file.name) ? beside(file.root, file.path) : undefined} />
  return <Note>There is no preview for this kind of file.</Note>
}

/** A copy the server re-encoded, made when asked for. */
function Converted({ file }: { file: Seen }) {
  const [state, setState] = useState('loading')
  const url = `/api/video/${file.id}`
  useEffect(() => {
    if (state !== 'loading' && state !== 'converting') return
    let current = true
    const look = () =>
      fetch(url, { headers: { range: 'bytes=0-0' } }).then(
        async (r) => current && setState(r.status === 202 ? (await r.json()).state : r.ok ? 'ready' : 'failed'),
        () => {},
      )
    look()
    const timer = setInterval(look, 5000)
    return () => {
      current = false
      clearInterval(timer)
    }
  }, [url, state])
  if (state === 'ready') return <div className={middle}><video className="max-h-full max-w-full" controls autoPlay src={url} /></div>
  return (
    <div className={`${middle} flex-col gap-3 text-center text-muted`}>
      {state === 'converting' ? (
        <p>Converting. This can take longer than the video itself; you can close this and come back.</p>
      ) : (
        <>
          <p>This browser can't play this format.{state === 'failed' ? ' Converting it failed.' : ''}</p>
          {state !== 'loading' && (
            <button className="btn-primary" onClick={() => api(`/video/${file.id}`, {}).then(() => setState('converting'), fail)}>
              Convert it for playing
            </button>
          )}
        </>
      )}
    </div>
  )
}

const SHOWN = 200_000

const Markdown = lazy(() => import('./md/Markdown').then((m) => ({ default: m.Markdown })))

function Text({ url, markdown }: { url: string; markdown?: Resolve }) {
  const [text, setText] = useState<string | null>(null)
  useEffect(() => {
    const gone = new AbortController()
    fetch(url, { headers: { range: `bytes=0-${SHOWN - 1}` }, signal: gone.signal })
      .then(async (r) => {
        if (r.status === 416) return setText('')
        if (!r.ok) throw new Error()
        const bytes = await r.arrayBuffer()
        let shown = new TextDecoder().decode(bytes)
        // old Thai files; a few stray marks may just be a character cut in half at the end
        if ((shown.match(/\uFFFD/g)?.length ?? 0) > 3) shown = new TextDecoder('windows-874').decode(bytes)
        setText(bytes.byteLength >= SHOWN ? `${shown}\n\n… (the rest is in the download)` : shown)
      })
      .catch(() => gone.signal.aborted || setText('Could not read the file.'))
    return () => gone.abort()
  }, [url])
  // text, never markup: React escapes it, so an HTML file is shown as its source
  if (text !== null && markdown)
    return (
      <Suspense fallback={<Note>Loading…</Note>}>
        <div className="mx-auto max-w-[72ch] p-5">
          <Markdown source={text} resolve={markdown} />
        </div>
      </Suspense>
    )
  return text === null ? <Note>Loading…</Note> : <pre className="p-4 text-sm break-words whitespace-pre-wrap">{text}</pre>
}

function Pdf({ url }: { url: string }) {
  const [doc, setDoc] = useState<PDFDocumentProxy | null>(null)
  const [error, setError] = useState('')
  useEffect(() => {
    let gone = false
    let close = () => {}
    ;(async () => {
      const pdfjs = await import('pdfjs-dist')
      pdfjs.GlobalWorkerOptions.workerSrc = new URL('pdfjs-dist/build/pdf.worker.min.mjs', import.meta.url).href
      const task = pdfjs.getDocument({ url, wasmUrl: '/pdfjs/wasm/', cMapUrl: '/pdfjs/cmaps/', cMapPacked: true, standardFontDataUrl: '/pdfjs/standard_fonts/' })
      close = () => void task.destroy()
      if (gone) return close()
      const loaded = await task.promise
      if (!gone) setDoc(loaded)
    })().catch(() => gone || setError("This PDF can't be shown. Download it to open it."))
    return () => {
      gone = true
      close()
    }
  }, [url])
  if (error) return <Note>{error}</Note>
  if (!doc) return <Note>Loading…</Note>
  return (
    <div className="flex flex-col items-center gap-3 bg-lane p-3">
      {Array.from({ length: doc.numPages }, (_, i) => (
        <Page key={i} doc={doc} number={i + 1} />
      ))}
    </div>
  )
}

/** Drawn only when it comes near the screen, so a long document opens at once. */
function Page({ doc, number }: { doc: PDFDocumentProxy; number: number }) {
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const el = box.current!
    let drawn = false
    const watch = new IntersectionObserver(
      async ([entry]) => {
        if (!entry?.isIntersecting || drawn) return
        drawn = true
        const page = await doc.getPage(number)
        const scale = (el.clientWidth / page.getViewport({ scale: 1 }).width) * Math.min(devicePixelRatio, 2)
        const viewport = page.getViewport({ scale })
        const canvas = document.createElement('canvas')
        canvas.width = viewport.width
        canvas.height = viewport.height
        canvas.className = 'w-full'
        await page.render({ canvas, viewport }).promise
        el.style.minHeight = ''
        el.replaceChildren(canvas)
      },
      { rootMargin: '600px' },
    )
    watch.observe(el)
    return () => watch.disconnect()
  }, [doc, number])
  return <div ref={box} className="w-full max-w-3xl bg-white shadow" style={{ minHeight: '60vh' }} aria-label={`Page ${number}`} />
}
