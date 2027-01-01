import { Facet } from '@codemirror/state'
import { contentUrl } from '../api'

export type Resolve = (url: string) => string | null

/** How the editor in use turns an address in the text into one to fetch. */
export const images = Facet.define<Resolve, Resolve>({ combine: (v) => v[0] ?? (() => null) })

/** Pictures are written as paths from the file's own folder, so that they also work when the folder is read on the server. */
export const beside = (root: string | null, file: string): Resolve => {
  const folder = file.split('/').slice(0, -1)
  return (url) => {
    if (/^(https?:\/\/|\/api\/)/i.test(url)) return url
    // nothing with a scheme (javascript:, data:) and nothing from the top of the site
    if (/^([a-z][a-z0-9+.-]*:|\/|#)/i.test(url)) return null
    const parts = [...folder]
    for (const piece of url.split('/')) {
      let name = piece
      try {
        name = decodeURIComponent(piece)
      } catch {
        // a lone % in a file name
      }
      if (name === '..') parts.pop()
      else if (name && name !== '.') parts.push(name)
    }
    return contentUrl(root, parts.join('/'))
  }
}
