export type Person = { username: string; display_name?: string; color?: string; avatar?: string | null }

export const shownName = (p: Person) => p.display_name || p.username

// dark enough for white initials in both themes
export const COLORS = ['#2f5bd3', '#8a5cd0', '#b92f6f', '#c23b3b', '#b05a14', '#2b7d4c', '#11757d', '#566273']
const colorOf = (name: string) => COLORS[[...name].reduce((n, c) => n + c.codePointAt(0)!, 0) % COLORS.length]!

/** A person's picture, or their initials on their colour. */
export function Avatar({ person, size = 32 }: { person: Person; size?: number }) {
  const box = { width: size, height: size }
  if (person.avatar) return <img src={`/api/avatars/${person.avatar}`} alt="" className="shrink-0 rounded-full object-cover" style={box} />
  return (
    <span aria-hidden className="inline-flex shrink-0 items-center justify-center rounded-full font-semibold text-white" style={{ ...box, background: person.color || colorOf(person.username), fontSize: size * 0.4 }}>
      {[...shownName(person)].slice(0, 2).join('').toUpperCase()}
    </span>
  )
}
