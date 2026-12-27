// The private folder's file format (docs/PRIVATE-FOLDER.md). Everything here runs in the browser; the server never
// sees a key, a name or a byte of content. Kept free of React and the DOM so it can be tested on its own.

export const CHUNK = 1 << 20
const TAG = 16
const HEADER = 44
const MAGIC = 'CLDYPRV1'
const ITERATIONS = 600_000

export type Details = { name: string; size: number; modified: number; type: string }
export type Wrapped = { iv: string; ct: string }
export type Keys = { v: 1; kdf: 'PBKDF2-SHA256'; iterations: number; salt: string; pass: Wrapped; recovery: Wrapped }
/** The folder key, usable only to derive each file's key. */
export type FolderKey = CryptoKey

export class Damaged extends Error {
  constructor() {
    super('This file is damaged, cut off or not from this folder.')
  }
}

const utf8 = new TextEncoder()
type Bytes = Uint8Array<ArrayBuffer>
const bytes = (s: string): Bytes => new Uint8Array(utf8.encode(s))
const random = (n: number) => crypto.getRandomValues(new Uint8Array(n))
export const base64 = (b: Uint8Array) => btoa(Array.from(b, (c) => String.fromCharCode(c)).join(''))
export const unbase64 = (s: string): Bytes => Uint8Array.from(atob(s), (c) => c.charCodeAt(0))
export const hex = (b: Uint8Array) => Array.from(b, (c) => c.toString(16).padStart(2, '0')).join('')

const aes = (raw: Bytes) => crypto.subtle.importKey('raw', raw, 'AES-GCM', false, ['encrypt', 'decrypt'])

async function derive(from: CryptoKey, salt: Bytes, info: string) {
  return crypto.subtle.deriveKey({ name: 'HKDF', hash: 'SHA-256', salt, info: bytes(info) }, from, { name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt'])
}
const hkdf = (raw: Bytes) => crypto.subtle.importKey('raw', raw, 'HKDF', false, ['deriveKey'])

async function fromPassphrase(passphrase: string, salt: Bytes, iterations: number) {
  const base = await crypto.subtle.importKey('raw', bytes(passphrase.normalize('NFC')), 'PBKDF2', false, ['deriveKey'])
  return crypto.subtle.deriveKey({ name: 'PBKDF2', hash: 'SHA-256', salt, iterations }, base, { name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt'])
}

async function seal(key: CryptoKey, data: Bytes, aad?: Bytes): Promise<Wrapped> {
  const iv = random(12)
  const ct = await crypto.subtle.encrypt({ name: 'AES-GCM', iv, ...(aad && { additionalData: aad }) }, key, data)
  return { iv: base64(iv), ct: base64(new Uint8Array(ct)) }
}

async function open(key: CryptoKey, w: Wrapped, aad?: Bytes): Promise<Bytes> {
  return new Uint8Array(await crypto.subtle.decrypt({ name: 'AES-GCM', iv: unbase64(w.iv), ...(aad && { additionalData: aad }) }, key, unbase64(w.ct)))
}

// ---------- the folder key ----------

const recoveryKey = async (code: string, salt: Bytes) => {
  const clean = code.toLowerCase().replace(/[^0-9a-f]/g, '')
  if (clean.length !== 64) throw new Error('A recovery key is 64 letters and digits.')
  const raw = Uint8Array.from(clean.match(/../g)!, (h) => parseInt(h, 16))
  return derive(await hkdf(raw), salt, 'cloudy private recovery v1')
}

async function wrap(raw: Bytes, passphrase: string, salt: Bytes) {
  return seal(await fromPassphrase(passphrase, salt, ITERATIONS), raw)
}

/** A new folder key, wrapped by the passphrase and by a recovery key that is only ever shown now. */
export async function createKeys(passphrase: string) {
  const raw = random(32)
  const salt = random(16)
  const recovery = hex(random(32)).match(/.{8}/g)!.join('-')
  const keys: Keys = { v: 1, kdf: 'PBKDF2-SHA256', iterations: ITERATIONS, salt: base64(salt), pass: await wrap(raw, passphrase, salt), recovery: await seal(await recoveryKey(recovery, salt), raw) }
  return { keys, recovery, key: await hkdf(raw) }
}

async function unwrap(keys: Keys, secret: string, recovery: boolean): Promise<Bytes> {
  if (keys.v !== 1 || keys.kdf !== 'PBKDF2-SHA256') throw new Error('This folder was made by a newer Cloudy.')
  const salt = unbase64(keys.salt)
  const wrapping = recovery ? await recoveryKey(secret, salt) : await fromPassphrase(secret, salt, keys.iterations)
  try {
    return await open(wrapping, recovery ? keys.recovery : keys.pass)
  } catch {
    throw new Error(recovery ? 'That is not the recovery key.' : 'Wrong passphrase.')
  }
}

export async function unlock(keys: Keys, secret: string, recovery = false): Promise<FolderKey> {
  return hkdf(await unwrap(keys, secret, recovery))
}

/** The same folder key under a new passphrase. The recovery key stays. */
export async function rewrap(keys: Keys, secret: string, recovery: boolean, passphrase: string): Promise<Keys> {
  const raw = await unwrap(keys, secret, recovery)
  const salt = unbase64(keys.salt)
  return { ...keys, iterations: ITERATIONS, pass: await wrap(raw, passphrase, salt) }
}

// ---------- files ----------

/** 7 zero bytes, the block's number, and whether it is the last: a block can't be moved, dropped or added. */
function nonce(counter: number, last: boolean) {
  const n = new Uint8Array(12)
  new DataView(n.buffer).setUint32(7, counter)
  n[11] = last ? 1 : 0
  return n
}

const block = (key: CryptoKey, header: Bytes, counter: number, last: boolean) => ({ key, params: { name: 'AES-GCM', iv: nonce(counter, last), additionalData: header } })

/** What one file will be on disk, block by block. Each call has its own random salt, so its own key. */
export async function encrypt(folder: FolderKey, file: Blob, details: Details) {
  const json = JSON.stringify(details)
  // padded, so the length says little about the name
  const plain = bytes(json + ' '.repeat(255 - ((utf8.encode(json).length + 255) % 256)))
  const salt = random(32)
  const header = new Uint8Array(HEADER)
  header.set(bytes(MAGIC))
  header.set([1, 20], 8)
  new DataView(header.buffer).setUint16(10, plain.length + TAG)
  header.set(salt, 12)
  const key = await derive(folder, salt, 'cloudy private file v1')
  const sealBlock = async (data: Bytes, counter: number, last: boolean) => {
    const b = block(key, header, counter, last)
    return new Uint8Array(await crypto.subtle.encrypt(b.params, b.key, data))
  }
  const count = Math.max(1, Math.ceil(file.size / CHUNK))
  return {
    length: HEADER + plain.length + TAG + file.size + count * TAG,
    async *blocks() {
      const meta = await sealBlock(plain, 0, false)
      const first = new Uint8Array(HEADER + meta.length)
      first.set(header)
      first.set(meta, HEADER)
      yield first
      for (let i = 0; i < count; i++) {
        const data = new Uint8Array(await file.slice(i * CHUNK, (i + 1) * CHUNK).arrayBuffer())
        yield await sealBlock(data, i + 1, i === count - 1)
      }
    },
  }
}

async function start(folder: FolderKey, head: Bytes) {
  if (head.length < HEADER || new TextDecoder().decode(head.slice(0, 8)) !== MAGIC || head[8] !== 1 || head[9] !== 20) throw new Damaged()
  const header = head.slice(0, HEADER)
  const metaLength = new DataView(header.buffer).getUint16(10)
  if (head.length < HEADER + metaLength) throw new Damaged()
  const salt = header.slice(12)
  const key = await derive(folder, salt, 'cloudy private file v1')
  const openBlock = async (data: Bytes, counter: number, last: boolean) => {
    const b = block(key, header, counter, last)
    try {
      return new Uint8Array(await crypto.subtle.decrypt(b.params, b.key, data))
    } catch {
      throw new Damaged()
    }
  }
  const details = JSON.parse(new TextDecoder().decode(await openBlock(head.slice(HEADER, HEADER + metaLength), 0, false))) as Details
  return { salt, details, dataAt: HEADER + metaLength, openBlock }
}

/** The name and date, from the start of a file; and the name it was renamed to, if that is really this file's. */
export async function details(folder: FolderKey, head: Bytes, sealedName?: string | null) {
  const file = await start(folder, head)
  let name = file.details.name
  if (sealedName) {
    try {
      const key = await derive(folder, file.salt, 'cloudy private name v1')
      name = new TextDecoder().decode(await open(key, JSON.parse(sealedName) as Wrapped, file.salt))
    } catch {
      // another file's name, or damaged: the one inside stands
    }
  }
  return { ...file.details, name, salt: file.salt }
}

export async function sealName(folder: FolderKey, salt: Bytes, name: string) {
  return JSON.stringify(await seal(await derive(folder, salt, 'cloudy private name v1'), bytes(name), salt))
}

/**
 * Decrypts a whole file, giving each piece to `write`. Throws unless every block is there, in place and untouched.
 * Pieces are handed out before the end is checked, so the caller must throw away what it wrote if this throws.
 */
export async function decrypt(folder: FolderKey, source: ReadableStream<Uint8Array>, write: (piece: Bytes) => Promise<void> | void) {
  const reader = source.getReader()
  let held = new Uint8Array(0)
  let done = false
  /** Makes at least `n` bytes available, or all there are. */
  const fill = async (n: number) => {
    const parts = [held]
    let have = held.length
    while (have < n && !done) {
      const next = await reader.read()
      if (next.done) done = true
      else {
        parts.push(next.value as Bytes)
        have += next.value.length
      }
    }
    if (parts.length === 1) return
    held = new Uint8Array(have)
    let at = 0
    for (const p of parts) {
      held.set(p, at)
      at += p.length
    }
  }
  const take = (n: number) => {
    const out = held.slice(0, n)
    held = held.slice(n)
    return out
  }
  await fill(HEADER)
  const size = held.length >= HEADER ? new DataView(held.buffer, held.byteOffset).getUint16(10) : 0
  await fill(HEADER + size)
  const file = await start(folder, held)
  take(file.dataAt)
  let written = 0
  for (let counter = 1; ; counter++) {
    // one byte more than a block, to know whether this one is the last
    await fill(CHUNK + TAG + 1)
    const last = held.length <= CHUNK + TAG
    const piece = await file.openBlock(take(CHUNK + TAG), counter, last)
    written += piece.length
    await write(piece)
    if (last) break
  }
  if (written !== file.details.size) throw new Damaged()
  return file.details
}
