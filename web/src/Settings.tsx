import { useCallback, useEffect, useState } from 'react'
import { api, type AdminModel, type Device, type LanInfo, type PasskeyInfo } from './api'
import { passkeyHostProblem, passkeyLogin, passkeysSupported, registerPasskey } from './passkey'

const ago = (t: number) => {
  const s = Math.max(0, Date.now() / 1000 - t)
  if (s < 90) return 'just now'
  if (s < 5400) return `${Math.round(s / 60)} min ago`
  if (s < 129600) return `${Math.round(s / 3600)} h ago`
  return `${Math.round(s / 86400)} days ago`
}

function ReauthDialog({ hasPasskeys, onDone, onCancel }: { hasPasskeys: boolean; onDone: () => void; onCancel: () => void }) {
  const [pw, setPw] = useState('')
  const [err, setErr] = useState('')
  const attempt = async (fn: () => Promise<void>) => {
    setErr('')
    try {
      await fn()
      onDone()
    } catch (e) {
      setErr((e as Error).message)
    }
  }
  return (
    <div className="scrim" role="dialog" aria-modal="true" aria-label="Confirm it's you">
      <form className="card dialog" onSubmit={(e) => { e.preventDefault(); attempt(() => api.reauth(pw)) }}>
        <h2>Confirm it's you</h2>
        <p className="dim">This change needs your password or passkey again.</p>
        {hasPasskeys && passkeysSupported() && !passkeyHostProblem() && (
          <button type="button" className="primary" onClick={() => attempt(() => passkeyLogin('', true))}>Use passkey</button>
        )}
        <input type="password" autoFocus aria-label="Password" placeholder="Password" value={pw} onChange={(e) => setPw(e.target.value)} />
        {err && <div className="err" role="alert">{err}</div>}
        <div className="actions"><button type="button" onClick={onCancel}>Cancel</button><button disabled={!pw}>Confirm</button></div>
      </form>
    </div>
  )
}

export function Settings({ onClose, onSignOut, onModelsChanged, onPasskeysChanged }: { onClose: () => void; onSignOut: () => void; onModelsChanged: () => void; onPasskeysChanged: () => void }) {
  const [models, setModels] = useState<AdminModel[]>([])
  const [devices, setDevices] = useState<Device[]>([])
  const [keys, setKeys] = useState<PasskeyInfo[]>([])
  const [lan, setLan] = useState<LanInfo | null>(null)
  const [err, setErr] = useState('')
  const [pending, setPending] = useState<(() => Promise<void>) | null>(null)

  const load = useCallback(async () => {
    try {
      const [m, d, k, l] = await Promise.all([api.adminModels().catch(() => []), api.devices(), api.passkeys(), api.lan().catch(() => null)])
      setModels(m)
      setLan(l)
      setDevices(d)
      setKeys(k)
    } catch (e) {
      setErr((e as Error).message)
    }
  }, [])
  useEffect(() => { load() }, [load])

  /** Runs an action; if the server wants a fresh login, asks for it and retries once. */
  const guarded = async (fn: () => Promise<void>) => {
    setErr('')
    try {
      await fn()
      await load()
      onPasskeysChanged()
    } catch (e) {
      if ((e as Error).message === 'reauth_required') setPending(() => fn)
      else setErr((e as Error).message)
    }
  }

  const patchModel = async (name: string, p: Parameters<typeof api.updateModel>[1]) => {
    await api.updateModel(name, p).catch((e) => setErr(e.message))
    await load()
    onModelsChanged()
  }

  return (
    <div className="settings">
      <div className="row head"><h1>Settings</h1><span className="actions"><button onClick={onSignOut}>Sign out</button><button className="primary" onClick={onClose}>Done</button></span></div>
      {err && <div className="err" role="alert">{err}</div>}

      <section>
        <h2>Models in the dropdown</h2>
        <p className="dim">Tick the models people can pick. Downloading and deleting models is done on the Mac with <code>kestrel models</code>.</p>
        {models.length === 0 && <div className="dim">No Ollama models found. Is Ollama running?</div>}
        {models.map((m) => (
          <label key={m.name} className="row">
            <input type="checkbox" checked={m.visible} onChange={(e) => patchModel(m.name, { visible: e.target.checked })} />
            <span>{m.name}</span>
            <button disabled={!m.visible || m.is_default} onClick={(e) => { e.preventDefault(); patchModel(m.name, { is_default: true }) }}>
              {m.is_default ? 'Default' : 'Make default'}
            </button>
          </label>
        ))}
      </section>

      <section>
        <h2>Passkeys</h2>
        {keys.length === 0 && <p className="dim">A passkey is required before Kestrel can go on the internet.</p>}
        {keys.map((k) => (
          <div key={k.id} className="row"><span>{k.name}</span><span className="dim">added {ago(k.created_at)}</span>
            <button onClick={() => guarded(() => api.deletePasskey(k.id))}>Remove</button></div>
        ))}
        {passkeyHostProblem() && <p className="dim">{passkeyHostProblem()}</p>}
        <button
          className="primary"
          disabled={!passkeysSupported() || !!passkeyHostProblem()}
          onClick={() => guarded(() => registerPasskey(`${navigator.platform || 'Device'} passkey`))}
        >Add passkey</button>
      </section>

      {lan && (
        <section>
          <h2>Wi-Fi access</h2>
          <p className="dim">Let phones and other devices on your home network connect directly, without the tunnel. This connection is not encrypted, so only turn it on for a network you trust.</p>
          <label className="row">
            <input type="checkbox" checked={lan.enabled} onChange={(e) => guarded(async () => { await api.setLan(e.target.checked) })} />
            <span>Allow devices on my network</span>
          </label>
          {lan.enabled && lan.urls.map((u) => <div key={u} className="row"><code>{u}</code></div>)}
          {lan.enabled && <p className="dim">Enter one of these addresses in the Kestrel app on your phone.</p>}
        </section>
      )}

      <section>
        <h2>Signed-in devices</h2>
        {devices.map((d) => (
          <div key={d.id} className="row">
            <span>{d.name}{d.current && <em className="badge">this device</em>}</span>
            <span className="dim">{ago(d.last_seen)}</span>
            {!d.current && <button onClick={() => guarded(() => api.revokeDevice(d.id))}>Sign out</button>}
          </div>
        ))}
      </section>

      {pending && (
        <ReauthDialog
          hasPasskeys={keys.length > 0}
          onCancel={() => setPending(null)}
          onDone={() => { const fn = pending; setPending(null); guarded(fn) }}
        />
      )}
    </div>
  )
}
