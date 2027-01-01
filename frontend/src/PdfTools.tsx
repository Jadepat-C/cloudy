// Changing PDFs: text, highlights and a drawn signature on the pages, filling forms, joining and taking apart.
// Done in the browser; the server only stores the result. Words are put in as pictures when the PDF's built-in fonts
// can't write them (Thai and most other scripts), so that they look right everywhere.
import { degrees, PDFCheckBox, PDFDocument, PDFDropdown, PDFRadioGroup, PDFTextField, rgb, StandardFonts, type PDFImage, type PDFPage, type PDFWidgetAnnotation } from '@cantoo/pdf-lib'
import type { PDFDocumentProxy, PageViewport } from 'pdfjs-dist'
import { useEffect, useRef, useState, type PointerEvent } from 'react'
import { api, ApiError, contentUrl, errorText, fail, hashFor, join, type Listing } from './api'
import { ChevronLeft } from 'lucide-react'
import { ask, confirmAsk, Dialog, tell } from './ui'

/** Something added to a page, in the page's own points as they appear on screen (from the top left). */
type Item = { key: number; page: number; x: number; y: number; w: number; h: number } & ({ kind: 'mark' } | { kind: 'picture'; src: string })
type Field = { name: string; kind: 'text' | 'box' | 'choice'; value: string; options: string[] }
type Opened = { name: string; root: string | null; path: string; rev: string; writable: boolean }
type Tool = 'move' | 'text' | 'sign' | 'mark'

/** The built-in fonts write Western European letters only. */
const plain = (s: string) => /^[\x20-\x7e\xa0-\xff\r\n]*$/.test(s)

/** Words as a picture, drawn by the browser, which knows how to place Thai vowels and tone marks. */
function picture(text: string, size: number) {
  const scale = 4
  const font = `${size * scale}px sans-serif`
  const lines = text.split('\n')
  const canvas = document.createElement('canvas')
  const measure = canvas.getContext('2d')!
  measure.font = font
  const width = Math.max(...lines.map((l) => measure.measureText(l).width), 1)
  // tall enough for a tone mark above a vowel and a vowel below
  const line = size * scale * 1.5
  canvas.width = Math.ceil(width) + 2 * scale
  canvas.height = Math.ceil(line * lines.length)
  const draw = canvas.getContext('2d')!
  draw.font = font
  draw.textBaseline = 'middle'
  lines.forEach((l, i) => draw.fillText(l, scale, line * (i + 0.5)))
  return { src: canvas.toDataURL('image/png'), w: canvas.width / scale, h: canvas.height / scale }
}

/** A PDF opened through a public link: where it is in the link, and what to do around it. */
export type Visitor = { token: string; path: string; name: string; onClose: () => void; onSaved: () => void }
type Props = { id: string; visitor?: undefined } | { id?: undefined; visitor: Visitor }

/** What the visitor's copy is called on the server right now, so that a newer change isn't written over. */
async function revision({ token, path }: Visitor) {
  if (!path) return (await api<{ rev: string }>(`/public/${token}`)).rev
  const folder = path.split('/').slice(0, -1).join('/')
  const listed = await api<{ entries: { path: string; rev: string }[] }>(`/public/${token}/files?path=${encodeURIComponent(folder)}`)
  const found = listed.entries.find((e) => e.path === path)
  if (!found) throw new Error()
  return found.rev
}

/** Hands the visitor their own work when it can't be saved over the file. */
function keep(bytes: Uint8Array, name: string) {
  const a = document.createElement('a')
  a.href = URL.createObjectURL(new Blob([bytes as BlobPart], { type: 'application/pdf' }))
  a.download = name
  a.click()
  setTimeout(() => URL.revokeObjectURL(a.href), 60_000)
}

export default function PdfTools({ id, visitor }: Props) {
  const [opened, setOpened] = useState<Opened | null>(null)
  const [data, setData] = useState<Uint8Array | null>(null)
  const [view, setView] = useState<PDFDocumentProxy | null>(null)
  const [fields, setFields] = useState<Field[]>([])
  const [filled, setFilled] = useState<Record<string, string>>({})
  const [items, setItems] = useState<Item[]>([])
  const [tool, setTool] = useState<Tool>('move')
  const [signature, setSignature] = useState<{ src: string; w: number; h: number } | null>(null)
  const [dialog, setDialog] = useState<'' | 'sign' | 'join'>('')
  const [status, setStatus] = useState('')
  const [error, setError] = useState('')
  const changed = items.length > 0 || Object.keys(filled).length > 0
  const next = useRef(1)

  /** Takes new bytes as the document being worked on. */
  async function show(bytes: Uint8Array) {
    const pdfjs = await import('pdfjs-dist')
    pdfjs.GlobalWorkerOptions.workerSrc = new URL('pdfjs-dist/build/pdf.worker.min.mjs', import.meta.url).href
    // pdf.js takes the buffer over, so it gets a copy
    const loaded = await pdfjs.getDocument({ data: bytes.slice(), wasmUrl: '/pdfjs/wasm/', cMapUrl: '/pdfjs/cmaps/', cMapPacked: true, standardFontDataUrl: '/pdfjs/standard_fonts/' }).promise
    const doc = await PDFDocument.load(bytes)
    const found: Field[] = []
    for (const f of doc.getForm().getFields()) {
      const name = f.getName()
      if (f instanceof PDFTextField) found.push({ name, kind: 'text', value: f.getText() ?? '', options: [] })
      else if (f instanceof PDFCheckBox) found.push({ name, kind: 'box', value: f.isChecked() ? 'yes' : '', options: [] })
      else if (f instanceof PDFDropdown) found.push({ name, kind: 'choice', value: f.getSelected()[0] ?? '', options: f.getOptions() })
      else if (f instanceof PDFRadioGroup) found.push({ name, kind: 'choice', value: f.getSelected() ?? '', options: f.getOptions() })
    }
    setData(bytes)
    setView(loaded)
    setFields(found)
    setFilled({})
    setItems([])
  }

  async function load() {
    const o: Opened = visitor
      ? { name: visitor.name, root: null, path: visitor.path, rev: await revision(visitor), writable: true }
      : await api<Opened>(`/pdf/${id}`)
    const url = visitor ? `/api/public/${visitor.token}/content?path=${encodeURIComponent(visitor.path)}` : contentUrl(o.root, o.path)
    const response = await fetch(url, { cache: 'no-store' })
    if (!response.ok) throw new Error()
    await show(new Uint8Array(await response.arrayBuffer()))
    setOpened(o)
  }
  useEffect(() => {
    load().catch((e) => setError(e?.message?.includes('encrypted') ? 'This PDF is password-protected, so it can’t be changed here.' : errorText(e)))
  }, [id, visitor?.token, visitor?.path])

  useEffect(() => {
    const warn = (e: BeforeUnloadEvent) => changed && e.preventDefault()
    addEventListener('beforeunload', warn)
    return () => removeEventListener('beforeunload', warn)
  }, [changed])

  /** The document with everything added so far. */
  async function build() {
    const doc = await PDFDocument.load(data!)
    const images = new Map<string, PDFImage>()
    const image = async (src: string) => images.get(src) ?? images.set(src, await doc.embedPng(src)).get(src)!
    const viewports = new Map<number, PageViewport>()
    for (const item of items) {
      const viewport = viewports.get(item.page) ?? (await view!.getPage(item.page + 1)).getViewport({ scale: 1 })
      viewports.set(item.page, viewport)
      const page = doc.getPage(item.page)
      // the corner that is bottom left on screen; turned pages are handled by turning what is drawn with them
      const [x, y] = viewport.convertToPdfPoint(item.x, item.y + item.h)
      const where = { x, y, width: item.w, height: item.h, rotate: degrees(viewport.rotation) }
      if (item.kind === 'mark') page.drawRectangle({ ...where, color: rgb(1, 0.9, 0), opacity: 0.4 })
      else page.drawImage(await image(item.src), where)
    }
    const form = doc.getForm()
    const font = await doc.embedFont(StandardFonts.Helvetica)
    // a widget need not say which page it is on, so look for it among each page's annotations
    const pageOf = (widget: PDFWidgetAnnotation): PDFPage => {
      const found = doc.getPages().find((p) => p.node.Annots()?.asArray().some((a) => doc.context.lookup(a) === widget.dict))
      if (!found) throw new Error('A form field is on no page, so it can’t be filled here.')
      return found
    }
    for (const [name, value] of Object.entries(filled)) {
      const field = form.getField(name)
      if (field instanceof PDFCheckBox) {
        value ? field.check() : field.uncheck()
        field.defaultUpdateAppearances()
      } else if (field instanceof PDFRadioGroup) {
        if (value) {
          field.select(value)
          field.defaultUpdateAppearances()
        }
      } else if (field instanceof PDFDropdown && plain(value)) {
        if (value) {
          field.select(value)
          field.defaultUpdateAppearances(font)
        }
      } else if (field instanceof PDFTextField || field instanceof PDFDropdown) {
        if (field instanceof PDFTextField && plain(value)) {
          field.setText(value)
          field.defaultUpdateAppearances(font)
        } else {
          // drawn onto the page where the box was, and the box removed: it could not show these letters
          for (const widget of field.acroField.getWidgets()) {
            const r = widget.getRectangle()
            const page = pageOf(widget)
            const size = Math.min(14, Math.max(8, r.height * 0.6))
            const words = picture(value, size)
            const fit = Math.min(1, r.width / words.w, r.height / words.h)
            page.drawImage(await image(words.src), { x: r.x, y: r.y + (r.height - words.h * fit) / 2, width: words.w * fit, height: words.h * fit })
          }
          form.removeField(field)
        }
      }
    }
    // only the fields changed above are redrawn: others may hold letters the built-in font can't write
    return doc.save({ updateFieldAppearances: false })
  }

  const working = async (label: string, work: () => Promise<string>) => {
    setStatus(label)
    try {
      setStatus(await work())
    } catch (e) {
      setStatus(`Failed: ${e instanceof Error && !('code' in e) ? e.message : errorText(e)}`)
    }
  }

  const save = () =>
    working('Saving…', async () => {
      const bytes = await build()
      if (visitor) {
        const res = await fetch(`/api/public/${visitor.token}/replace?path=${encodeURIComponent(visitor.path)}&rev=${encodeURIComponent(opened!.rev)}`, { method: 'PUT', body: bytes as BodyInit })
        const r = await res.json().catch(() => null)
        if (res.status === 409 && r?.error === 'changed') {
          keep(bytes, opened!.name)
          return 'Someone else changed this file, so yours was not saved over it. Your copy has been downloaded.'
        }
        if (!res.ok) throw new ApiError(r?.error ?? 'failed')
        await show(bytes)
        setOpened({ ...opened!, rev: r.rev })
        visitor.onSaved()
        return 'Saved.'
      }
      const res = await fetch(`/api/pdf/${id}?rev=${opened!.rev}`, { method: 'PUT', body: bytes as BodyInit })
      const r = await res.json()
      if (!res.ok) throw new Error(r.error)
      if (r.conflict) {
        tell(`The file was changed somewhere else meanwhile. Your work is kept as “${r.name}”, which is open now.`, { bad: true })
        setItems([])
        setFilled({})
        location.hash = `#/pdf/${r.id}`
        return ''
      }
      await show(bytes)
      setOpened({ ...opened!, rev: r.rev })
      return 'Saved. The earlier file is in its versions.'
    })

  /** A new file beside this one. */
  async function upload(name: string, bytes: Uint8Array) {
    const folder = opened!.path.split('/').slice(0, -1).join('/')
    const listing = await api<Listing>(`/files?path=${encodeURIComponent(folder)}${opened!.root ? `&root=${opened!.root}` : ''}`)
    if (listing.entries.some((e) => e.name === name)) throw new Error(`“${name}” already exists.`)
    const encode = (s: string) => btoa(String.fromCharCode(...new TextEncoder().encode(s)))
    const metadata = `path ${encode(join(folder, name))}${opened!.root ? `,root ${encode(opened!.root)}` : ''}`
    const made = await fetch('/api/uploads', { method: 'POST', headers: { 'upload-length': String(bytes.length), 'upload-metadata': metadata, 'tus-resumable': '1.0.0' } })
    if (!made.ok) throw new Error(made.status === 403 ? "You can't add files to this folder." : 'Could not create the file.')
    const sent = await fetch(made.headers.get('location')!, { method: 'PATCH', headers: { 'upload-offset': '0', 'content-type': 'application/offset+octet-stream', 'tus-resumable': '1.0.0' }, body: bytes as BodyInit })
    if (!sent.ok) throw new Error('Could not save the file.')
  }

  const extract = async () => {
    const count = view!.numPages
    const typed = (await ask('Extract pages', { label: 'Pages', body: `Which pages (1–${count}) should go into a new file? For example 1-3, 5`, action: 'Continue' }))?.trim()
    if (!typed) return
    const pages: number[] = []
    for (const part of typed.split(',')) {
      const m = part.trim().match(/^(\d+)(?:\s*-\s*(\d+))?$/)
      const [from, to] = m ? [Number(m[1]), Number(m[2] ?? m[1])] : [0, 0]
      if (!m || from < 1 || to > count || from > to) return tell(`“${part.trim()}” is not a page or range between 1 and ${count}.`, { bad: true })
      for (let i = from; i <= to; i++) pages.push(i - 1)
    }
    const suggested = opened!.name.replace(/\.pdf$/i, ` pages ${typed.replace(/\s/g, '')}.pdf`)
    const name = (await ask('Name of the new file', { value: suggested, label: 'Name of the new file', action: 'Save', stem: true }))?.trim()
    if (!name) return
    working('Writing…', async () => {
      const source = await PDFDocument.load(await build())
      const target = await PDFDocument.create()
      for (const page of await target.copyPages(source, pages)) target.addPage(page)
      await upload(name.endsWith('.pdf') ? name : `${name}.pdf`, await target.save())
      return `Saved as ${name}.`
    })
  }

  const joinWith = (others: ArrayBuffer[]) =>
    working('Joining…', async () => {
      const target = await PDFDocument.load(await build())
      for (const bytes of others) {
        const source = await PDFDocument.load(bytes)
        for (const page of await target.copyPages(source, source.getPageIndices())) target.addPage(page)
      }
      await show(await target.save())
      // not on disk yet: Save keeps it, Extract makes a new file of it
      setItems([{ key: next.current++, page: 0, x: 0, y: 0, w: 0, h: 0, kind: 'mark' }])
      return 'Joined. Press Save to keep it.'
    })

  async function place(page: number, x: number, y: number, w = 0, h = 0) {
    const key = next.current++
    if (tool === 'mark' && w > 3 && h > 3) setItems((i) => [...i, { key, page, x, y, w, h, kind: 'mark' }])
    if (tool === 'text') {
      const text = await ask('Add text', { label: 'Text to add', action: 'Add' })
      if (text?.trim()) {
        setItems((i) => [...i, { key, page, x, y, kind: 'picture', ...picture(text, 14) }])
        setTool('move')
      }
    }
    if (tool === 'sign' && signature) {
      setItems((i) => [...i, { key, page, x: x - signature.w / 2, y: y - signature.h / 2, kind: 'picture', ...signature }])
      setTool('move')
    }
  }

  const leave = () => (changed ? confirmAsk('Leave without saving?', { body: 'What you added to this PDF will be lost.', action: 'Leave', danger: true }) : Promise.resolve(true))
  if (error)
    return (
      <p className="m-auto p-6 text-center">
        {error}{' '}
        {visitor ? (
          <button className="cursor-pointer underline" onClick={visitor.onClose}>
            Close
          </button>
        ) : (
          <a className="underline" href="#/files">
            Back to files
          </a>
        )}
      </p>
    )
  if (!opened || !view) return <p className="m-auto p-6 text-muted">Loading…</p>
  const button = (t: Tool, label: string) => (
    <button className={tool === t ? 'btn-primary' : 'btn'} aria-pressed={tool === t} onClick={() => (t === 'sign' ? setDialog('sign') : setTool(t))}>
      {label}
    </button>
  )
  return (
    <div className="flex h-dvh flex-col">
      <header className="flex flex-wrap items-center gap-2 border-b border-line bg-paper p-2">
        {visitor ? (
          <button className="btn" onClick={() => void leave().then((yes) => yes && visitor.onClose())}>
            <ChevronLeft size={16} /> Back
          </button>
        ) : (
          <a className="btn" href={hashFor(opened.root, opened.path.split('/').slice(0, -1).join('/'))} onClick={(e) => {
            if (!changed) return
            e.preventDefault()
            const to = e.currentTarget.hash
            leave().then((yes) => yes && (location.hash = to))
          }}>
            <ChevronLeft size={16} /> Files
          </a>
        )}
        <h1 className="min-w-0 flex-1 truncate font-semibold">{opened.name}</h1>
        {button('move', 'Move')}
        {button('text', 'Add text')}
        {button('sign', 'Sign')}
        {button('mark', 'Highlight')}
        {!visitor && (
          <>
            <button className="btn" onClick={() => setDialog('join')}>
              Join
            </button>
            <button className="btn" onClick={extract}>
              Extract pages
            </button>
          </>
        )}
        <button className="btn-primary" disabled={!changed || !opened.writable} onClick={save}>
          Save
        </button>
        <p className="w-full text-sm text-muted" role="status">
          {status || (!opened.writable ? 'You may not change this file.' : tool === 'sign' ? 'Click where the signature goes.' : tool === 'text' ? 'Click where the text starts.' : tool === 'mark' ? 'Drag over what to highlight.' : 'Drag what you added to move it; × removes it.')}
        </p>
      </header>
      <div className="min-h-0 flex-1 overflow-auto bg-lane p-3">
        {fields.length > 0 && (
          <form className="mx-auto mb-3 max-w-3xl space-y-2 rounded-xl border border-line bg-paper p-3" onSubmit={(e) => e.preventDefault()}>
            <h2 className="font-semibold">Form</h2>
            {fields.map((f) => {
              const value = filled[f.name] ?? f.value
              const set = (v: string) => setFilled((all) => ({ ...all, [f.name]: v }))
              return (
                <label key={f.name} className="flex flex-wrap items-center gap-2 text-sm">
                  <span className="w-40 truncate">{f.name}</span>
                  {f.kind === 'box' ? (
                    <input type="checkbox" checked={!!value} onChange={(e) => set(e.target.checked ? 'yes' : '')} />
                  ) : f.kind === 'choice' ? (
                    <select className="field !w-auto" value={value} onChange={(e) => set(e.target.value)}>
                      <option value="">—</option>
                      {f.options.map((o) => (
                        <option key={o}>{o}</option>
                      ))}
                    </select>
                  ) : (
                    <input className="field !w-auto flex-1" value={value} onChange={(e) => set(e.target.value)} />
                  )}
                </label>
              )
            })}
          </form>
        )}
        <div className="mx-auto flex max-w-3xl flex-col gap-3">
          {Array.from({ length: view.numPages }, (_, i) => (
            <Page
              key={`${view.fingerprints[0]}-${view.numPages}-${i}`}
              doc={view}
              page={i}
              tool={tool}
              items={items.filter((x) => x.page === i && x.w > 0)}
              onPlace={place}
              onMove={(key, x, y) => setItems((all) => all.map((it) => (it.key === key ? { ...it, x, y } : it)))}
              onRemove={(key) => setItems((all) => all.filter((it) => it.key !== key))}
            />
          ))}
        </div>
      </div>
      {dialog === 'sign' && (
        <SignaturePad
          onClose={() => setDialog('')}
          onDone={(s) => {
            setSignature(s)
            setTool('sign')
            setDialog('')
          }}
        />
      )}
      {dialog === 'join' && (
        <Join
          opened={opened}
          onClose={() => setDialog('')}
          onJoin={(others) => {
            setDialog('')
            joinWith(others)
          }}
        />
      )}
    </div>
  )
}

type PageProps = {
  doc: PDFDocumentProxy
  page: number
  tool: Tool
  items: Item[]
  onPlace: (page: number, x: number, y: number, w?: number, h?: number) => void
  onMove: (key: number, x: number, y: number) => void
  onRemove: (key: number) => void
}

function Page({ doc, page, tool, items, onPlace, onMove, onRemove }: PageProps) {
  const box = useRef<HTMLDivElement>(null)
  const canvas = useRef<HTMLCanvasElement>(null)
  const [size, setSize] = useState<{ w: number; h: number } | null>(null)
  const [scale, setScale] = useState(1)
  const drag = useRef<{ x: number; y: number; key?: number; left?: number; top?: number } | null>(null)

  useEffect(() => {
    let gone = false
    doc.getPage(page + 1).then(async (p) => {
      const natural = p.getViewport({ scale: 1 })
      if (gone) return
      setSize({ w: natural.width, h: natural.height })
      const c = canvas.current!
      const viewport = p.getViewport({ scale: Math.min(devicePixelRatio, 2) * (box.current!.clientWidth / natural.width) })
      c.width = viewport.width
      c.height = viewport.height
      await p.render({ canvas: c, viewport }).promise
    }).catch(fail)
    return () => {
      gone = true
    }
  }, [doc, page])

  // screen pixels per point
  useEffect(() => {
    if (!size) return
    const watch = new ResizeObserver(([entry]) => entry && setScale(entry.contentRect.width / size.w))
    watch.observe(box.current!)
    return () => watch.disconnect()
  }, [size])

  const at = (e: PointerEvent) => {
    const r = box.current!.getBoundingClientRect()
    return { x: (e.clientX - r.left) / scale, y: (e.clientY - r.top) / scale }
  }
  return (
    <div
      ref={box}
      data-page={page + 1}
      className={`relative w-full bg-white shadow ${tool === 'move' ? '' : 'cursor-crosshair touch-none'}`}
      style={{ aspectRatio: size ? `${size.w} / ${size.h}` : '3 / 4' }}
      onPointerDown={(e) => {
        if (tool === 'mark') {
          drag.current = at(e)
          box.current!.setPointerCapture(e.pointerId)
        }
      }}
      onPointerMove={(e) => {
        const d = drag.current
        if (d?.key) onMove(d.key, d.left! + at(e).x - d.x, d.top! + at(e).y - d.y)
      }}
      onPointerUp={(e) => {
        const d = drag.current
        drag.current = null
        if (tool === 'mark' && d) {
          const to = at(e)
          onPlace(page, Math.min(d.x, to.x), Math.min(d.y, to.y), Math.abs(to.x - d.x), Math.abs(to.y - d.y))
        }
      }}
      onClick={(e) => {
        if (tool === 'text' || tool === 'sign') {
          const r = box.current!.getBoundingClientRect()
          onPlace(page, (e.clientX - r.left) / scale, (e.clientY - r.top) / scale)
        }
      }}
    >
      <canvas ref={canvas} className="h-full w-full" />
      {items.map((it) => (
        <div
          key={it.key}
          data-item={it.kind}
          className={`group absolute ${it.kind === 'mark' ? 'bg-yellow-300/40' : ''} ${tool === 'move' ? 'cursor-move touch-none outline outline-dashed outline-accent' : ''}`}
          style={{ left: it.x * scale, top: it.y * scale, width: it.w * scale, height: it.h * scale }}
          onPointerDown={(e) => {
            if (tool !== 'move') return
            e.stopPropagation()
            drag.current = { ...at(e), key: it.key, left: it.x, top: it.y }
            box.current!.setPointerCapture(e.pointerId)
          }}
        >
          {it.kind === 'picture' && <img className="pointer-events-none h-full w-full" src={it.src} alt="" />}
          {tool === 'move' && (
            <button className="absolute -top-3 -right-3 h-6 w-6 rounded-full border border-line bg-paper text-sm" aria-label="Remove" onPointerDown={(e) => e.stopPropagation()} onClick={() => onRemove(it.key)}>
              ×
            </button>
          )}
        </div>
      ))}
    </div>
  )
}

/** Draw with a finger, pen or mouse; cut to what was drawn. */
function SignaturePad({ onDone, onClose }: { onDone: (s: { src: string; w: number; h: number }) => void; onClose: () => void }) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const bounds = useRef<{ x1: number; y1: number; x2: number; y2: number } | null>(null)
  const down = useRef(false)
  const point = (e: PointerEvent) => {
    const r = canvas.current!.getBoundingClientRect()
    return [((e.clientX - r.left) * canvas.current!.width) / r.width, ((e.clientY - r.top) * canvas.current!.height) / r.height] as const
  }
  const grow = (x: number, y: number) => {
    const b = bounds.current
    bounds.current = b ? { x1: Math.min(b.x1, x), y1: Math.min(b.y1, y), x2: Math.max(b.x2, x), y2: Math.max(b.y2, y) } : { x1: x, y1: y, x2: x, y2: y }
  }
  const use = () => {
    const b = bounds.current
    if (!b) return
    const out = document.createElement('canvas')
    out.width = b.x2 - b.x1 + 12
    out.height = b.y2 - b.y1 + 12
    out.getContext('2d')!.drawImage(canvas.current!, b.x1 - 6, b.y1 - 6, out.width, out.height, 0, 0, out.width, out.height)
    const width = Math.min(160, out.width / 3)
    onDone({ src: out.toDataURL('image/png'), w: width, h: (width * out.height) / out.width })
  }
  return (
    <Dialog title="Draw your signature" onClose={onClose}>
      <canvas
        ref={canvas}
        width={900}
        height={300}
        aria-label="Signature"
        className="w-full touch-none rounded-md border border-line bg-white"
        onPointerDown={(e) => {
          down.current = true
          canvas.current!.setPointerCapture(e.pointerId)
          const c = canvas.current!.getContext('2d')!
          const [x, y] = point(e)
          c.lineWidth = 5
          c.lineCap = c.lineJoin = 'round'
          c.strokeStyle = '#0a1a6b'
          c.beginPath()
          c.moveTo(x, y)
          grow(x, y)
        }}
        onPointerMove={(e) => {
          if (!down.current) return
          const c = canvas.current!.getContext('2d')!
          const [x, y] = point(e)
          c.lineTo(x, y)
          c.stroke()
          grow(x, y)
        }}
        onPointerUp={() => (down.current = false)}
      />
      <div className="mt-3 flex gap-2">
        <button className="btn-primary" onClick={use}>
          Use it
        </button>
        <button
          className="btn"
          onClick={() => {
            canvas.current!.getContext('2d')!.clearRect(0, 0, 900, 300)
            bounds.current = null
          }}
        >
          Clear
        </button>
      </div>
    </Dialog>
  )
}

/** Other PDFs to put after this one: from the same folder, or from this device. */
function Join({ opened, onJoin, onClose }: { opened: Opened; onJoin: (others: ArrayBuffer[]) => void; onClose: () => void }) {
  const folder = opened.path.split('/').slice(0, -1).join('/')
  const [names, setNames] = useState<string[]>([])
  const [chosen, setChosen] = useState<string[]>([])
  useEffect(() => {
    api<Listing>(`/files?path=${encodeURIComponent(folder)}${opened.root ? `&root=${opened.root}` : ''}`).then(
      (l) => setNames(l.entries.filter((e) => !e.is_dir && /\.pdf$/i.test(e.name) && e.name !== opened.name).map((e) => e.name)),
      fail,
    )
  }, [folder, opened])
  const join_ = async () => {
    const all = await Promise.all(chosen.map(async (name) => (await fetch(contentUrl(opened.root, join(folder, name)))).arrayBuffer()))
    onJoin(all)
  }
  return (
    <Dialog title="Join PDFs" onClose={onClose}>
      <p className="mb-2 text-sm text-muted">Added after this document, in the order you tick them.</p>
      <ul className="max-h-60 overflow-auto text-sm">
        {names.length === 0 && <li className="text-muted">No other PDF in this folder.</li>}
        {names.map((n) => (
          <li key={n}>
            <label className="flex items-center gap-2 py-1">
              <input type="checkbox" checked={chosen.includes(n)} onChange={(e) => setChosen(e.target.checked ? [...chosen, n] : chosen.filter((c) => c !== n))} />
              {n} {chosen.includes(n) && <span className="text-muted">({chosen.indexOf(n) + 1})</span>}
            </label>
          </li>
        ))}
      </ul>
      <div className="mt-3 flex flex-wrap items-center gap-2">
        <button className="btn-primary" disabled={!chosen.length} onClick={() => join_().catch(fail)}>
          Join
        </button>
        <label className="btn">
          From this device…
          <input type="file" accept="application/pdf" multiple hidden onChange={(e) => Promise.all([...(e.target.files ?? [])].map((f) => f.arrayBuffer())).then(onJoin, fail)} />
        </label>
      </div>
    </Dialog>
  )
}
