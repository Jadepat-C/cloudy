import { useEffect, useRef, useState, type ReactNode } from 'react'
import { errorText } from './api'

export function Dialog({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    if (!ref.current?.open) ref.current?.showModal()
  }, [])
  return (
    <dialog ref={ref} onClose={onClose} className="w-[min(32rem,calc(100vw-2rem))] rounded-xl border border-line p-5 shadow-xl">
      <div className="mb-3 flex items-start justify-between gap-3">
        <h2 className="min-w-0 break-words text-lg font-semibold">{title}</h2>
        <button className="btn" onClick={onClose}>
          Close
        </button>
      </div>
      {children}
    </dialog>
  )
}

/** Runs a form action and shows what happened. */
export function useAction() {
  const [message, setMessage] = useState('')
  const run = async (work: () => Promise<string>) => {
    try {
      setMessage(await work())
    } catch (e) {
      setMessage(errorText(e))
    }
  }
  return { message, run }
}

export function Card({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="space-y-3 rounded-xl border border-line bg-paper p-4 shadow">
      <h2 className="font-semibold">{title}</h2>
      {children}
    </section>
  )
}
