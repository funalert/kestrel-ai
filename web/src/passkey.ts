import { getToken, setToken } from './api'

// WebAuthn sends raw bytes as base64url in JSON; the browser API wants ArrayBuffers.
const toBuf = (s: string) => {
  const b = atob(s.replace(/-/g, '+').replace(/_/g, '/').padEnd(Math.ceil(s.length / 4) * 4, '='))
  return Uint8Array.from(b, (c) => c.charCodeAt(0)).buffer
}
const toB64 = (b: ArrayBuffer) =>
  btoa(String.fromCharCode(...new Uint8Array(b))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')

async function post<T>(path: string, body?: unknown, auth = false): Promise<T> {
  const token = getToken()
  const res = await fetch(path, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', ...(auth && token ? { Authorization: `Bearer ${token}` } : {}) },
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  const text = await res.text()
  const json = text ? JSON.parse(text) : {}
  if (!res.ok) throw new Error(json.error ?? res.statusText)
  return json
}

export const passkeysSupported = () => typeof PublicKeyCredential !== 'undefined'

/** Passkeys are tied to the hostname, and browsers reject IP addresses. */
export const passkeyHostProblem = () =>
  location.hostname === '127.0.0.1' ? 'Open this page at http://localhost:8787 to use passkeys.' : ''

export async function registerPasskey(name: string) {
  const { challenge_id, options } = await post<{ challenge_id: string; options: any }>('/api/passkeys/register/start', undefined, true)
  const pk = options.publicKey
  pk.challenge = toBuf(pk.challenge)
  pk.user.id = toBuf(pk.user.id)
  pk.excludeCredentials = (pk.excludeCredentials ?? []).map((c: any) => ({ ...c, id: toBuf(c.id) }))
  const cred = (await navigator.credentials.create({ publicKey: pk })) as PublicKeyCredential
  const r = cred.response as AuthenticatorAttestationResponse
  await post('/api/passkeys/register/finish', {
    challenge_id,
    name,
    credential: {
      id: cred.id,
      rawId: toB64(cred.rawId),
      type: cred.type,
      response: { attestationObject: toB64(r.attestationObject), clientDataJSON: toB64(r.clientDataJSON) },
      extensions: cred.getClientExtensionResults(),
    },
  }, true)
}

/** Signs in with a passkey. With `reauth`, renews the current device's re-auth window instead of making a new token. */
export async function passkeyLogin(deviceName: string, reauth = false) {
  const { challenge_id, options } = await post<{ challenge_id: string; options: any }>('/api/passkey/login/start')
  const pk = options.publicKey
  pk.challenge = toBuf(pk.challenge)
  pk.allowCredentials = (pk.allowCredentials ?? []).map((c: any) => ({ ...c, id: toBuf(c.id) }))
  const cred = (await navigator.credentials.get({ publicKey: pk })) as PublicKeyCredential
  const r = cred.response as AuthenticatorAssertionResponse
  const out = await post<{ token?: string }>(
    '/api/passkey/login/finish',
    {
      challenge_id,
      device_name: deviceName,
      credential: {
        id: cred.id,
        rawId: toB64(cred.rawId),
        type: cred.type,
        response: {
          authenticatorData: toB64(r.authenticatorData),
          clientDataJSON: toB64(r.clientDataJSON),
          signature: toB64(r.signature),
          userHandle: r.userHandle ? toB64(r.userHandle) : undefined,
        },
        extensions: cred.getClientExtensionResults(),
      },
    },
    reauth,
  )
  if (out.token) setToken(out.token)
}
