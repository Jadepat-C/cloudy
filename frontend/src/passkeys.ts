import { api } from './api'

const encode = (b: ArrayBuffer) => btoa(String.fromCharCode(...new Uint8Array(b))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
const decode = (s: string) => Uint8Array.from(atob(s.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0))

export const passkeysWork = () => typeof PublicKeyCredential !== 'undefined'

export async function addPasskey(name: string, password: string) {
  const o = await api<{ challenge: string; rp: string; user: string; name: string; algorithms: number[]; exclude: string[] }>('/me/passkeys/begin', { password })
  const made = (await navigator.credentials.create({
    publicKey: {
      challenge: decode(o.challenge),
      rp: { id: o.rp, name: 'Cloudy' },
      user: { id: decode(o.user), name: o.name, displayName: o.name },
      pubKeyCredParams: o.algorithms.map((alg) => ({ type: 'public-key' as const, alg })),
      excludeCredentials: o.exclude.map((id) => ({ type: 'public-key' as const, id: decode(id) })),
      authenticatorSelection: { residentKey: 'required', userVerification: 'required' },
    },
  })) as PublicKeyCredential
  const r = made.response as AuthenticatorAttestationResponse
  const key = r.getPublicKey()
  if (!key) throw new Error('this browser can not hand over the key')
  await api('/me/passkeys', { name, client: encode(r.clientDataJSON), authenticator: encode(r.getAuthenticatorData()), public_key: encode(key), alg: r.getPublicKeyAlgorithm() })
}

export async function passkeySignIn() {
  const o = await api<{ challenge: string; rp: string }>('/auth/passkey/begin', {})
  const got = (await navigator.credentials.get({ publicKey: { challenge: decode(o.challenge), rpId: o.rp, userVerification: 'required' } })) as PublicKeyCredential
  const r = got.response as AuthenticatorAssertionResponse
  await api('/auth/passkey', {
    id: encode(got.rawId),
    client: encode(r.clientDataJSON),
    authenticator: encode(r.authenticatorData),
    signature: encode(r.signature),
    user: r.userHandle ? encode(r.userHandle) : '',
  })
}
