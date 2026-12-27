// The private folder's format against tampering. Run: node tests/private-format.mjs  (Node 23.6 or newer)
import * as c from '../frontend/src/private-crypto.ts'

let failed = 0
const check = (name, ok) => (console.log(ok ? 'ok  ' : 'FAIL', name), ok || failed++)
const join = (parts) => new Uint8Array(Buffer.concat(parts))
const fails = async (work) => work().then(() => false, () => true)

const { keys, recovery, key } = await c.createKeys('correct horse battery')
const build = async (data, name, folder = key) => {
  const e = await c.encrypt(folder, new Blob([data]), { name, size: data.length, modified: 5, type: 'text/plain' })
  const parts = []
  for await (const b of e.blocks()) parts.push(b)
  const all = join(parts)
  if (all.length !== e.length) throw new Error('length announced wrongly')
  return { all, parts }
}
// in uneven pieces, as a network gives it
const read = async (bytes, folder = key) => {
  const out = []
  let at = 0
  const source = new ReadableStream({ pull: (s) => (at >= bytes.length ? s.close() : s.enqueue(bytes.slice(at, (at += 700_001)))) })
  const d = await c.decrypt(folder, source, (p) => out.push(p))
  return { data: join(out), d }
}
const pattern = (n) => Uint8Array.from({ length: n }, (_, i) => (i * 31 + (i >> 16)) & 255)

for (const n of [0, 1, c.CHUNK - 1, c.CHUNK, c.CHUNK + 1, 3 * c.CHUNK]) {
  const data = pattern(n)
  const { d, data: back } = await read((await build(data, 'x')).all)
  check(`round trip of ${n} bytes`, Buffer.from(back).equals(Buffer.from(data)) && d.size === n)
}
const long = 'รายงานภาษีประจำปีของครอบครัว'.repeat(8) + '.pdf'
const thai = await build(pattern(10), long)
check('a long Thai name', (await c.details(key, thai.all.slice(0, 8192))).name === long)

const data = pattern(3 * c.CHUNK + 100)
const { all, parts } = await build(data, 'secret.txt')
const other = await build(data, 'other.txt')
const flip = (at) => { const x = all.slice(); x[at] ^= 1; return x }
const [head, b1, b2, b3, b4] = parts
for (const [name, bad] of [
  ['a changed header', flip(20)], ['a changed magic', flip(0)], ['a changed name block', flip(60)], ['a changed data block', flip(all.length - 100)],
  ['swapped blocks', join([head, b2, b1, b3, b4])], ['a dropped last block', join([head, b1, b2, b3])], ['a cut block', all.slice(0, all.length - 5)],
  ['an appended block', join([head, b1, b2, b3, b4, b4])], ['a repeated block', join([head, b1, b1, b2, b3, b4])],
  ["another file's block", join([head, b1, other.parts[2], b3, b4])], ['only the header', all.slice(0, head.length)], ['nothing', new Uint8Array()],
]) check(`${name} is refused`, await fails(() => read(bad)))

const d = await c.details(key, all.slice(0, 8192))
const od = await c.details(key, other.all.slice(0, 8192))
const sealed = await c.sealName(key, d.salt, 'renamed.txt')
check('renamed', (await c.details(key, all.slice(0, 8192), sealed)).name === 'renamed.txt')
check("another file's new name is not taken over", (await c.details(key, other.all.slice(0, 8192), sealed)).name === od.name)
check('neither name nor content is readable', !Buffer.from(all).includes('secret.txt') && !Buffer.from(all).includes(Buffer.from(data.slice(0, 64))))

check('wrong passphrase', await fails(() => c.unlock(keys, 'correct horse batterz')))
check('passphrase opens it', (await read(all, await c.unlock(keys, 'correct horse battery'))).d.name === 'secret.txt')
check('recovery key opens it', (await read(all, await c.unlock(keys, recovery.toUpperCase().replaceAll('-', ' '), true))).d.name === 'secret.txt')
check('wrong recovery key', await fails(() => c.unlock(keys, '0'.repeat(64), true)))
const changed = await c.rewrap(keys, recovery, true, 'a brand new passphrase')
check('the old passphrase stops working', await fails(() => c.unlock(changed, 'correct horse battery')))
check('the new one and the recovery key work', (await read(all, await c.unlock(changed, 'a brand new passphrase'))).d.name === 'secret.txt'
  && (await read(all, await c.unlock(changed, recovery, true))).d.name === 'secret.txt')
check("another folder's key opens nothing", await fails(async () => read(all, (await c.createKeys('correct horse battery')).key)))

// for the decryptor written from the document alone
if (process.argv[2]) {
  const fs = await import('node:fs')
  fs.writeFileSync(`${process.argv[2]}/keys.json`, JSON.stringify(keys))
  fs.writeFileSync(`${process.argv[2]}/sample.enc`, all)
  fs.writeFileSync(`${process.argv[2]}/plain`, data)
  fs.writeFileSync(`${process.argv[2]}/recovery`, recovery)
}
process.exit(failed ? 1 : 0)
