#!/usr/bin/env node
// Decrypts a private folder without Cloudy: node tools/decrypt-private.mjs <Private.encrypted> <output folder>
// Written from docs/PRIVATE-FOLDER.md with Node's own crypto; it shares no code with the app.
import { createDecipheriv, hkdfSync, pbkdf2Sync } from 'node:crypto'
import { closeSync, mkdirSync, openSync, readdirSync, readFileSync, readSync, rmSync, writeSync } from 'node:fs'
import { join } from 'node:path'
import { createInterface } from 'node:readline/promises'

const [, , from, to] = process.argv
if (!from || !to) {
  console.error('usage: decrypt-private.mjs <Private.encrypted folder> <output folder>')
  process.exit(2)
}

function gcm(key, iv, data, aad) {
  const d = createDecipheriv('aes-256-gcm', key, iv, { authTagLength: 16 })
  if (aad) d.setAAD(aad)
  d.setAuthTag(data.subarray(data.length - 16))
  return Buffer.concat([d.update(data.subarray(0, data.length - 16)), d.final()])
}
const hkdf = (key, salt, info) => Buffer.from(hkdfSync('sha256', key, salt, info, 32))

let secret = process.env.CLOUDY_SECRET
if (!secret) {
  const ask = createInterface({ input: process.stdin, output: process.stderr })
  secret = await ask.question('Passphrase or recovery key (it will show as you type): ')
  ask.close()
}

const keys = JSON.parse(readFileSync(join(from, 'keys.json'), 'utf8'))
if (keys.v !== 1 || keys.kdf !== 'PBKDF2-SHA256') throw new Error('unknown keys.json')
const salt = Buffer.from(keys.salt, 'base64')
const clean = secret.toLowerCase().replace(/[\s-]/g, '')
const isRecovery = /^[0-9a-f]{64}$/.test(clean)
const wrapping = isRecovery
  ? hkdf(Buffer.from(clean, 'hex'), salt, 'cloudy private recovery v1')
  : pbkdf2Sync(Buffer.from(secret.normalize('NFC')), salt, keys.iterations, 32, 'sha256')
const slot = isRecovery ? keys.recovery : keys.pass
let folderKey
try {
  folderKey = gcm(wrapping, Buffer.from(slot.iv, 'base64'), Buffer.from(slot.ct, 'base64'))
} catch {
  console.error('That does not open this folder.')
  process.exit(1)
}

function exact(fd, n) {
  const b = Buffer.alloc(n)
  let have = 0
  while (have < n) {
    const got = readSync(fd, b, have, n - have)
    if (!got) break
    have += got
  }
  return b.subarray(0, have)
}

mkdirSync(to, { recursive: true })
let failed = 0
for (const file of readdirSync(from).filter((f) => f.endsWith('.enc'))) {
  const fd = openSync(join(from, file), 'r')
  let out, path
  try {
    const header = exact(fd, 44)
    if (header.length !== 44 || header.toString('latin1', 0, 8) !== 'CLDYPRV1' || header[8] !== 1 || header[9] !== 20) throw new Error('not an encrypted file')
    const key = hkdf(folderKey, header.subarray(12), 'cloudy private file v1')
    const nonce = (counter, last) => {
      const n = Buffer.alloc(12)
      n.writeUInt32BE(counter, 7)
      n[11] = last ? 1 : 0
      return n
    }
    const details = JSON.parse(gcm(key, nonce(0, false), exact(fd, header.readUInt16BE(10)), header).toString('utf8'))
    const name = details.name.replace(/[/\0]/g, '_').replace(/^\.\.?$/, '_')
    path = join(to, name)
    // never over something already there
    out = openSync(path, 'wx')
    let written = 0
    const full = (1 << 20) + 16
    let block = exact(fd, full)
    for (let counter = 1; ; counter++) {
      const next = block.length === full ? exact(fd, full) : Buffer.alloc(0)
      const last = next.length === 0
      const piece = gcm(key, nonce(counter, last), block, header)
      written += writeSync(out, piece)
      if (last) break
      block = next
    }
    if (written !== details.size) throw new Error('the wrong length')
    console.log(`${file} -> ${name}`)
  } catch (e) {
    failed++
    console.error(`${file}: ${e.code === 'EEXIST' ? 'a file of that name is already in the output folder' : `damaged or cut off (${e.message})`}`)
    if (out !== undefined) rmSync(path)
  } finally {
    if (out !== undefined) closeSync(out)
    closeSync(fd)
  }
}
process.exit(failed ? 1 : 0)
