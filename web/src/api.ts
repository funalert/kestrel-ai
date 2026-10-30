export type Conversation = { id: string; title: string; updated_at: number }
export type Message = { id: string; role: 'user' | 'assistant'; content: string; model: string | null }
export type Device = { id: string; name: string; created_at: number; last_seen: number; current: boolean }
export type PasskeyInfo = { id: string; name: string; created_at: number }
export type ModelEntry = { name: string; display_name: string; is_default: boolean }
export type LanInfo = { enabled: boolean; urls: string[] }
export type AdminModel = { name: string; visible: boolean; display_name: string | null; is_default: boolean }

const KEY = 'kestrel.token'
export const getToken = () => localStorage.getItem(KEY)
export const setToken = (t: string | null) => (t ? localStorage.setItem(KEY, t) : localStorage.removeItem(KEY))

export class ApiError extends Error {
  status: number
  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}

async function request<T>(path: string, init: RequestInit = {}): Promise<T> {
  const token = getToken()
  const res = await fetch(path, {
    ...init,
    headers: {
      'Content-Type': 'application/json',
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
      ...init.headers,
    },
  })
  if (res.status === 401 && token) setToken(null)
  if (!res.ok) {
    const body = await res.json().catch(() => ({}))
    throw new ApiError(res.status, body.error ?? res.statusText)
  }
  return res.status === 204 ? (undefined as T) : res.json()
}

const post = (body: unknown): RequestInit => ({ method: 'POST', body: JSON.stringify(body) })

export const api = {
  status: () => request<{ setup_required: boolean; passkeys: boolean }>('/api/status'),
  setup: (password: string, device_name: string) =>
    request<{ token: string }>('/api/setup', post({ password, device_name })),
  login: (password: string, device_name: string) =>
    request<{ token: string }>('/api/login', post({ password, device_name })),
  reauth: (password: string) => request<void>('/api/reauth', post({ password })),
  lan: () => request<LanInfo>('/api/lan'),
  setLan: (enabled: boolean) => request<LanInfo>('/api/lan', { method: 'PUT', body: JSON.stringify({ enabled }) }),
  devices: () => request<Device[]>('/api/devices'),
  revokeDevice: (id: string) => request<void>(`/api/devices/${id}`, { method: 'DELETE' }),
  passkeys: () => request<PasskeyInfo[]>('/api/passkeys'),
  deletePasskey: (id: string) => request<void>(`/api/passkeys/${id}`, { method: 'DELETE' }),
  deleteConversation: (id: string) => request<void>(`/api/conversations/${id}`, { method: 'DELETE' }),
  models: () => request<ModelEntry[]>('/api/models'),
  adminModels: () => request<AdminModel[]>('/api/admin/models'),
  updateModel: (name: string, patch: { visible?: boolean; display_name?: string | null; is_default?: boolean }) =>
    request<void>(`/api/admin/models/${encodeURIComponent(name)}`, { method: 'PUT', body: JSON.stringify(patch) }),
  conversations: () => request<Conversation[]>('/api/conversations'),
  newConversation: () => request<Conversation>('/api/conversations', { method: 'POST' }),
  messages: (id: string) => request<Message[]>(`/api/conversations/${id}/messages`),
}

/** POSTs a chat message and calls onToken for each streamed piece. SSE over fetch, since EventSource can't POST. */
export async function streamChat(
  id: string,
  content: string,
  model: string,
  onToken: (t: string) => void,
  signal?: AbortSignal,
): Promise<void> {
  const token = getToken()
  const res = await fetch(`/api/conversations/${id}/chat`, {
    method: 'POST',
    signal,
    headers: { 'Content-Type': 'application/json', ...(token ? { Authorization: `Bearer ${token}` } : {}) },
    body: JSON.stringify({ content, model }),
  })
  if (!res.ok || !res.body) {
    const body = await res.json().catch(() => ({}))
    throw new ApiError(res.status, body.error ?? res.statusText)
  }
  const reader = res.body.pipeThrough(new TextDecoderStream()).getReader()
  let buf = ''
  for (;;) {
    const { value, done } = await reader.read()
    if (done) return
    buf += value
    let i: number
    while ((i = buf.indexOf('\n\n')) >= 0) {
      const frame = buf.slice(0, i)
      buf = buf.slice(i + 2)
      let event = 'message'
      const data: string[] = []
      for (const line of frame.split('\n')) {
        if (line.startsWith('event:')) event = line.slice(6).trim()
        else if (line.startsWith('data:')) data.push(line.slice(line.charAt(5) === ' ' ? 6 : 5))
      }
      if (event === 'token') onToken(data.join('\n'))
      else if (event === 'error') throw new Error(data.join('\n'))
      else if (event === 'done') return
    }
  }
}
