import { useEffect, useRef, useState, type DragEvent } from 'react'
import { api, errorText, fail, hashFor, join, type Node } from './api'
import { tell } from './ui'
import { addUploads, dropped } from './uploads'

/** Sent after things were moved by dragging, so what is on screen is read again. */
export const MOVED = 'cloudy:moved'

const TYPE = 'application/x-cloudy'
type Held = { root: string | null; nodes: Node[] }
// kept here because a drag's data can't be read until it is dropped
let held: Held | null = null

export function startDrag(e: DragEvent, root: string | null, nodes: Node[]) {
  held = { root, nodes }
  e.dataTransfer.clearData()
  e.dataTransfer.setData(TYPE, '')
  e.dataTransfer.effectAllowed = 'move'
}
export const endDrag = () => (held = null)

/** A drag that began outside Cloudy and carries files. A dragged thumbnail claims to be a file too. */
export const fromComputer = (e: DragEvent) => e.dataTransfer.types.includes('Files') && !e.dataTransfer.types.includes(TYPE)

/** What of a drag would really change place: not into where it already is, nor into itself. */
function movable(from: Held, root: string | null, folder: string) {
  if (from.root !== root) return from.nodes
  return from.nodes.filter((n) => folder !== n.path.split('/').slice(0, -1).join('/') && folder !== n.path && !folder.startsWith(`${n.path}/`))
}

async function move(root: string | null, nodes: Node[], to_root: string | null, folder: string, name: string) {
  // Photos, Videos and Notes are made the first time something is put in them
  if (!to_root && ['Photos', 'Videos', 'Notes'].includes(folder)) await api('/folders', { path: folder }).catch(() => {})
  const done: { from: string; to: string }[] = []
  const failed: string[] = []
  for (const n of nodes) {
    const to = join(folder, n.name)
    try {
      await api('/move', { root, from: n.path, to_root, to_home: !to_root, to })
      done.push({ from: n.path, to })
      // the folder being looked at may be the one that moved
      const was = hashFor(root, n.path)
      if (location.hash === was || location.hash.startsWith(`${was}/`)) location.hash = hashFor(to_root, to) + location.hash.slice(was.length)
    } catch (e) {
      failed.push(`${n.name}: ${errorText(e)}`)
    }
  }
  dispatchEvent(new Event(MOVED))
  if (failed.length) tell(failed.join(' '), { bad: true })
  if (!done.length) return
  const what = nodes.length === 1 ? `“${nodes[0]!.name}”` : `${done.length} items`
  const undo = async () => {
    for (const d of done) await api('/move', { root, from: d.to, to: d.from }).catch(fail)
    dispatchEvent(new Event(MOVED))
  }
  // out of someone else's folder it is a copy, with the original in their trash: nothing to move back
  tell(`Moved ${what} to ${name}.`, { undo: root === to_root ? undo : undefined })
}

/** A menu entry that does something with what is dragged in Cloudy. Files from the computer aren't taken. */
export function useDropItems(act: (root: string | null, nodes: Node[]) => void) {
  const [over, setOver] = useState(false)
  const accepts = (e: DragEvent) => !!held && e.dataTransfer.types.includes(TYPE)
  const handlers = {
    onDragOver: (e: DragEvent) => {
      if (!accepts(e)) return
      e.preventDefault()
      e.dataTransfer.dropEffect = 'move'
      setOver(true)
    },
    onDragLeave: (e: DragEvent) => !e.currentTarget.contains(e.relatedTarget as globalThis.Node | null) && setOver(false),
    onDrop: (e: DragEvent) => {
      setOver(false)
      if (!accepts(e)) return
      e.preventDefault()
      const from = held!
      held = null
      act(from.root, from.nodes)
    },
  }
  return { over, handlers }
}

/** A file from the computer that misses every target would otherwise be opened by the browser, leaving Cloudy. */
export function ignoreStrayFiles() {
  for (const type of ['dragover', 'drop'] as const)
    addEventListener(type, (e) => {
      if (e.defaultPrevented || !e.dataTransfer?.types.includes('Files')) return
      e.preventDefault()
      e.dataTransfer.dropEffect = 'none'
    })
}

/** Makes something a place to drop on: to move what is dragged in Cloudy, or to upload files from the computer. */
export function useDrop(root: string | null, folder: string, name: string, enabled = true, hovered?: () => void) {
  const [over, setOver] = useState(false)
  const timer = useRef<number>(undefined)
  const leave = () => {
    setOver(false)
    clearTimeout(timer.current)
    timer.current = undefined
  }
  useEffect(() => () => clearTimeout(timer.current), [])
  const accepts = (e: DragEvent) => enabled && (fromComputer(e) || (!!held && e.dataTransfer.types.includes(TYPE) && movable(held, root, folder).length > 0))
  const handlers = {
    onDragOver: (e: DragEvent) => {
      if (!accepts(e)) return
      e.preventDefault()
      e.stopPropagation()
      e.dataTransfer.dropEffect = fromComputer(e) ? 'copy' : 'move'
      setOver(true)
      if (hovered) timer.current ??= window.setTimeout(hovered, 700)
    },
    onDragLeave: (e: DragEvent) => !e.currentTarget.contains(e.relatedTarget as globalThis.Node | null) && leave(),
    onDrop: (e: DragEvent) => {
      leave()
      if (!accepts(e)) return
      e.preventDefault()
      e.stopPropagation()
      if (fromComputer(e)) return void dropped(e.dataTransfer).then((files) => addUploads(files, root, folder), fail)
      const from = held!
      held = null
      void move(from.root, movable(from, root, folder), root, folder, name)
    },
  }
  return { over, handlers }
}
