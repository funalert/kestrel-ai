import { useCallback, useEffect, useState } from 'react'
import { api, getToken, setToken } from './api'
import { Auth } from './Auth'
import { Chat } from './Chat'

export default function App() {
  const [state, setState] = useState<'loading' | 'setup' | 'login' | 'chat' | 'down'>('loading')
  const [hasPasskeys, setHasPasskeys] = useState(false)
  const refresh = useCallback(async () => {
    try {
      const s = await api.status()
      setHasPasskeys(s.passkeys)
      setState(s.setup_required ? 'setup' : getToken() ? 'chat' : 'login')
    } catch {
      setState('down')
    }
  }, [])
  useEffect(() => { refresh() }, [refresh])
  const signOut = useCallback(() => { setToken(null); setState('login') }, [])
  const refreshPasskeys = useCallback(() => { api.status().then((s) => setHasPasskeys(s.passkeys)).catch(() => {}) }, [])

  if (state === 'loading') return null
  if (state === 'down') return <div className="center"><div className="card"><h1>Can't reach Kestrel</h1><p className="dim">Check that it is running on this Mac.</p><button onClick={refresh}>Retry</button></div></div>
  if (state === 'chat') return <Chat hasPasskeys={hasPasskeys} onSignOut={signOut} onPasskeysChanged={refreshPasskeys} />
  return <Auth setupRequired={state === 'setup'} hasPasskeys={hasPasskeys} onDone={refresh} />
}
