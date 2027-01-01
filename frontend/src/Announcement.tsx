import { useEffect, useState } from 'react'
import { Info, TriangleAlert, X } from 'lucide-react'
import { api } from './api'
import type { Notice } from './Server'

const CLOSED = 'closed-announcement'

/** The admin's notice across the top, until this person closes it. */
export function Announcement() {
  const [notice, setNotice] = useState<Notice | null>(null)
  const [closed, setClosed] = useState(() => localStorage.getItem(CLOSED))
  useEffect(() => {
    const look = () => void api<Notice | null>('/announcement').then(setNotice, () => {})
    look()
    const timer = setInterval(() => document.visibilityState === 'visible' && look(), 60000)
    addEventListener('cloudy:announcement', look)
    return () => {
      clearInterval(timer)
      removeEventListener('cloudy:announcement', look)
    }
  }, [])
  if (!notice || notice.id === closed) return null
  const Icon = notice.level === 'warning' ? TriangleAlert : Info
  return (
    <div role="status" className={`flex shrink-0 items-start gap-2 border-b border-line px-4 py-2 text-sm ${notice.level === 'warning' ? 'bg-danger/15' : 'bg-accent-soft'}`}>
      <Icon size={16} aria-hidden className="mt-0.5 shrink-0" />
      <p className="min-w-0 flex-1 break-words whitespace-pre-wrap">{notice.text}</p>
      <button
        type="button"
        className="btn-icon -my-1 shrink-0"
        aria-label="Close announcement"
        onClick={() => {
          localStorage.setItem(CLOSED, notice.id)
          setClosed(notice.id)
        }}
      >
        <X size={15} />
      </button>
    </div>
  )
}
