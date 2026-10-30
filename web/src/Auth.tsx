import { useState } from 'react'
import { api, setToken } from './api'
import { passkeyHostProblem, passkeyLogin, passkeysSupported } from './passkey'

export const deviceName = () => (/iPhone|iPad/.test(navigator.userAgent) ? 'iOS browser' : /Mac/.test(navigator.userAgent) ? 'Mac browser' : 'Web browser')

export function Auth({ setupRequired, hasPasskeys, onDone }: { setupRequired: boolean; hasPasskeys: boolean; onDone: () => void }) {
  const [pw, setPw] = useState('')
  const [err, setErr] = useState('')
  const [busy, setBusy] = useState(false)
  const run = async (fn: () => Promise<void>) => {
    setErr('')
    setBusy(true)
    try {
      await fn()
      onDone()
    } catch (e) {
      setErr((e as Error).message)
    } finally {
      setBusy(false)
    }
  }
  const usePasskey = hasPasskeys && passkeysSupported() && !passkeyHostProblem()
  return (
    <div className="center">
      <form
        className="card"
        onSubmit={(e) => {
          e.preventDefault()
          run(async () => setToken((await (setupRequired ? api.setup : api.login)(pw, deviceName())).token))
        }}
      >
        <h1>{setupRequired ? 'Set up Kestrel' : 'Sign in'}</h1>
        {setupRequired && <p className="dim">Choose an admin password of at least 12 characters. You can add a passkey right after.</p>}
        {usePasskey && !setupRequired && (
          <>
            <button type="button" className="primary" disabled={busy} onClick={() => run(() => passkeyLogin(deviceName()))}>
              Sign in with passkey
            </button>
            <div className="dim center-text">or use your password</div>
          </>
        )}
        <input type="password" aria-label="Password" autoFocus={!usePasskey} value={pw} onChange={(e) => setPw(e.target.value)} placeholder="Password" autoComplete={setupRequired ? 'new-password' : 'current-password'} />
        {err && <div className="err" role="alert">{err}</div>}
        <button className={usePasskey ? '' : 'primary'} disabled={!pw || busy}>{setupRequired ? 'Create admin' : 'Sign in'}</button>
        {hasPasskeys && passkeyHostProblem() && <p className="dim">{passkeyHostProblem()}</p>}
      </form>
    </div>
  )
}
