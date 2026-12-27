// What a file is, at a glance: a small sheet of paper with a folded corner and a coloured strip, the way Kanb's cards
// wear their label colour. A picture of the file sits on the same sheet.
import { thumbUrl } from './api'

const KINDS: [RegExp, string][] = [
  [/\.(docx?|odt|rtf)$/i, '#2f5bd3'],
  [/\.(xlsx?|ods|csv|tsv)$/i, '#1f7a4d'],
  [/\.(pptx?|odp)$/i, '#c4581c'],
  [/\.pdf$/i, '#c23b3b'],
  [/\.(jpe?g|png|gif|webp|avif|heic|heif|tiff?|bmp|svg|dng|cr2|cr3|nef|arw|raf)$/i, '#7a52c7'],
  [/\.(mp4|m4v|mov|mkv|webm|avi|mp3|m4a|aac|ogg|opus|wav|flac)$/i, '#b1397d'],
  [/\.(md|markdown|txt|log)$/i, '#566273'],
  [/\.(zip|gz|tgz|tar|7z|rar|zst|xz)$/i, '#8a6418'],
]

export function FileMark({ name, folder, thumb, large }: { name: string; folder?: boolean; thumb?: { id: string; modified: number } | null; large?: boolean }) {
  const box = large ? 'h-16 w-14' : 'h-9 w-8'
  if (folder)
    return (
      <svg className={`${box} shrink-0`} viewBox="0 0 32 36" aria-hidden>
        <path d="M2 8a2 2 0 0 1 2-2h8l3 3.5h13a2 2 0 0 1 2 2V29a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2Z" fill="#c78b1e" />
        <rect x="2" y="13" width="28" height="18" rx="2" fill="#e8ad3c" />
      </svg>
    )
  const colour = KINDS.find(([re]) => re.test(name))?.[1] ?? '#7d8899'
  const ext = name.includes('.') ? name.split('.').pop()!.slice(0, 4).toUpperCase() : ''
  if (thumb) {
    const picture = /\.(jpe?g|png|gif|webp|avif|heic|heif|tiff?|bmp|dng|cr2|cr3|nef|arw|raf|mp4|m4v|mov|mkv|webm|avi)$/i.test(name)
    return (
      <span className={`${box} relative flex shrink-0 items-center justify-center`}>
        <img className="max-h-full max-w-full rounded-[3px] border border-line bg-white object-cover" src={thumbUrl(thumb)} alt="" loading="lazy" />
        {/* a page of text is white all over at this size, so it keeps its label */}
        {!picture && (
          <span className="absolute inset-x-0 bottom-0 text-center text-[8px] leading-3 font-semibold text-white" style={{ background: colour }} aria-hidden>
            {ext}
          </span>
        )}
      </span>
    )
  }
  return (
    <svg className={`${box} shrink-0`} viewBox="0 0 32 36" aria-hidden>
      <path d="M5 2h15.5L28 9.5V32a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2Z" className="fill-paper stroke-line" strokeWidth="1.3" />
      <path d="M20.5 2 28 9.5h-5.5a2 2 0 0 1-2-2Z" className="fill-line" />
      <rect x="3" y="21" width="25" height="9" fill={colour} />
      <text x="15.5" y="28" textAnchor="middle" fontSize="7" fontWeight="600" fill="#fff">
        {ext}
      </text>
    </svg>
  )
}
