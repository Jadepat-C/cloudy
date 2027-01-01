import { useCallback, useEffect, useState } from 'react'
import { LogOut } from 'lucide-react'
import { Row, Rows } from './elements'
import { api, fail, when } from './api'
import { Card, confirmAsk, tell } from './ui'

type Session = { id: string; created: number; seen: number | null; ip: string | null; agent: string | null; current: boolean }
type Entry = { at: number; kind: string; detail: string; ip: string | null; agent: string | null }
type Password = { id: string; name: string; created: number; used: number | null }
export type Report = { sessions: Session[]; log: Entry[]; passwords: Password[] }

/** "Firefox on Linux", from what the browser says about itself. */
export function device(agent: string | null) {
  if (!agent) return 'Unknown device'
  const browser = [
    [/Edg\//, 'Edge'],
    [/OPR\//, 'Opera'],
    [/Firefox\/|FxiOS/, 'Firefox'],
    [/Chrome\/|CriOS/, 'Chrome'],
    [/Safari\//, 'Safari'],
  ].find(([r]) => (r as RegExp).test(agent))?.[1] as string | undefined
  const system = [
    [/iPhone/, 'iPhone'],
    [/iPad/, 'iPad'],
    [/Android/, 'Android'],
    [/Windows/, 'Windows'],
    [/Mac OS X|Macintosh/, 'Mac'],
    [/CrOS/, 'ChromeOS'],
    [/Linux/, 'Linux'],
  ].find(([r]) => (r as RegExp).test(agent))?.[1] as string | undefined
  if (browser) return system ? `${browser} on ${system}` : browser
  return agent.split(/[\s/]/)[0] || 'Unknown device'
}

const what = (e: Entry) =>
  e.kind === 'sign_in' ? `Signed in with ${e.detail}` : e.kind === 'sign_out' ? 'Signed out' : e.kind === 'password_reset' ? 'Password reset by email' : `Failed sign-in (${e.detail})`

const from = (ip: string | null) => (ip ? ` · ${ip}` : '')

export function useReport(url: string) {
  const [report, setReport] = useState<Report | null>(null)
  const load = useCallback(() => void api<Report>(url).then(setReport, fail), [url])
  useEffect(load, [load])
  return [report, load] as const
}

export function Browsers({ report, end, endOthers }: { report: Report; end: (id: string) => Promise<unknown>; endOthers?: () => Promise<unknown> }) {
  const others = report.sessions.filter((s) => !s.current).length
  return (
    <Card title="Signed-in browsers">
      <Rows empty="Not signed in anywhere.">
        {report.sessions.map((s) => (
          <Row
            key={s.id}
            title={
              <span title={s.agent ?? undefined}>
                {device(s.agent)}
                {s.current && <span className="ml-1.5 text-xs font-normal text-muted">(this browser)</span>}
              </span>
            }
            sub={`Last used ${when(s.seen ?? s.created)}${from(s.ip)}`}
          >
            {!s.current && (
              <button type="button" className="btn btn-sm" aria-label={`Sign out ${device(s.agent)}`} onClick={() => void end(s.id).catch(fail)}>
                Sign out
              </button>
            )}
          </Row>
        ))}
      </Rows>
      {endOthers && (
        <button
          type="button"
          className="btn-danger"
          disabled={!others}
          onClick={async () => {
            if (await confirmAsk('Sign out all other browsers?', { body: 'This browser stays signed in. Passwords made for devices (WebDAV) are separate.', action: 'Sign them out', danger: true })) await endOthers().then(() => tell('Signed out.'), fail)
          }}
        >
          <LogOut size={14} aria-hidden /> Sign out all other browsers
        </button>
      )}
    </Card>
  )
}

export function History({ log }: { log: Entry[] }) {
  return (
    <Card title="Sign-in history">
      <div className="max-h-96 overflow-y-auto">
        <Rows empty="Nothing yet.">
          {log.map((e, n) => (
            <Row
              key={n}
              title={<span className={e.kind === 'sign_in_failed' ? 'text-danger' : ''}>{what(e)}</span>}
              sub={
                <span title={e.agent ?? undefined}>
                  {when(e.at)} · {device(e.agent)}
                  {from(e.ip)}
                </span>
              }
            />
          ))}
        </Rows>
      </div>
    </Card>
  )
}
