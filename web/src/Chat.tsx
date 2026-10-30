import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { api, streamChat, type Conversation, type Message, type ModelEntry } from './api'
import { Logo } from './Logo'
import { Markdown } from './Markdown'
import { Settings } from './Settings'

const isDesktop = () => window.matchMedia('(min-width: 721px)').matches

function groupByDay(convs: Conversation[]) {
  const startOfToday = new Date().setHours(0, 0, 0, 0) / 1000
  const buckets: [string, Conversation[]][] = [['Today', []], ['Yesterday', []], ['Previous 7 days', []], ['Older', []]]
  for (const c of convs) {
    const i = c.updated_at >= startOfToday ? 0 : c.updated_at >= startOfToday - 86400 ? 1 : c.updated_at >= startOfToday - 7 * 86400 ? 2 : 3
    buckets[i][1].push(c)
  }
  return buckets.filter(([, list]) => list.length > 0)
}

export function Chat({ hasPasskeys, onSignOut, onPasskeysChanged }: { hasPasskeys: boolean; onSignOut: () => void; onPasskeysChanged: () => void }) {
  const [convs, setConvs] = useState<Conversation[]>([])
  const [active, setActive] = useState<string | null>(null)
  const [msgs, setMsgs] = useState<Message[]>([])
  const [models, setModels] = useState<ModelEntry[]>([])
  const [model, setModel] = useState('')
  const [text, setText] = useState('')
  const [query, setQuery] = useState('')
  const [busy, setBusy] = useState(false)
  const [err, setErr] = useState('')
  const [settings, setSettings] = useState(false)
  const [nav, setNav] = useState(isDesktop)
  const endRef = useRef<HTMLDivElement>(null)
  const abortRef = useRef<AbortController | null>(null)
  const inputRef = useRef<HTMLTextAreaElement>(null)

  const loadModels = useCallback(async () => {
    const list = await api.models()
    setModels(list)
    setModel((cur) => (list.some((m) => m.name === cur) ? cur : (list.find((m) => m.is_default) ?? list[0])?.name ?? ''))
  }, [])
  const loadConvs = useCallback(() => api.conversations().then(setConvs), [])

  useEffect(() => {
    Promise.all([loadModels(), loadConvs()]).catch((e) => (e.status === 401 ? onSignOut() : setErr(e.message)))
  }, [loadModels, loadConvs, onSignOut])
  useEffect(() => { endRef.current?.scrollIntoView({ block: 'end' }) }, [msgs])
  useEffect(() => {
    const el = inputRef.current
    if (el) { el.style.height = 'auto'; el.style.height = Math.min(el.scrollHeight, 180) + 'px' }
  }, [text])

  const groups = useMemo(() => {
    const q = query.trim().toLowerCase()
    return groupByDay(q ? convs.filter((c) => c.title.toLowerCase().includes(q)) : convs)
  }, [convs, query])

  const closeNavOnPhone = () => { if (!isDesktop()) setNav(false) }
  const open = async (id: string) => {
    setActive(id); setSettings(false); closeNavOnPhone(); setErr('')
    setMsgs(await api.messages(id).catch(() => []))
  }
  const fresh = () => { setActive(null); setMsgs([]); setSettings(false); closeNavOnPhone(); setErr(''); inputRef.current?.focus() }
  const remove = async (id: string) => {
    await api.deleteConversation(id).catch((e) => setErr(e.message))
    if (id === active) fresh()
    loadConvs()
  }

  const send = async () => {
    const content = text.trim()
    if (!content || !model || busy) return
    setErr(''); setBusy(true); setText('')
    const ctl = new AbortController()
    abortRef.current = ctl
    try {
      let id = active
      if (!id) { id = (await api.newConversation()).id; setActive(id) }
      setMsgs((m) => [...m, { id: 'u' + m.length, role: 'user', content, model: null }, { id: 'a' + m.length, role: 'assistant', content: '', model }])
      await streamChat(id, content, model, (t) =>
        setMsgs((m) => m.map((x, i) => (i === m.length - 1 ? { ...x, content: x.content + t } : x))), ctl.signal)
    } catch (e) {
      if ((e as Error).name !== 'AbortError') setErr((e as Error).message)
    } finally {
      setBusy(false); abortRef.current = null; loadConvs()
    }
  }

  return (
    <div className={'shell' + (nav ? ' nav-open' : '')}>
      <aside className="side" aria-hidden={!nav}>
        <div className="brand"><Logo size={22} /><span>Kestrel</span></div>
        <input className="search" type="search" placeholder="Search" aria-label="Search chats" value={query} onChange={(e) => setQuery(e.target.value)} />
        <nav aria-label="Conversations">
          {groups.length === 0 && <div className="dim pad">{query ? 'No matches' : 'No chats yet'}</div>}
          {groups.map(([label, list]) => (
            <div key={label} className="group">
              <h3>{label}</h3>
              {list.map((c) => (
                <div key={c.id} className={'conv' + (c.id === active ? ' on' : '')}>
                  <button onClick={() => open(c.id)} title={c.title}>{c.title}</button>
                  <button className="x" aria-label={`Delete ${c.title}`} onClick={() => remove(c.id)}>×</button>
                </div>
              ))}
            </div>
          ))}
        </nav>
        <button className="account" onClick={() => { setSettings(true); closeNavOnPhone() }}>
          <span className="avatar">K</span><span>Settings</span>
        </button>
      </aside>

      <main className="main" onClick={() => { if (nav && !isDesktop()) setNav(false) }}>
        <header className="top">
          <button className="glass icon" aria-label={nav ? 'Hide sidebar' : 'Show sidebar'} onClick={(e) => { e.stopPropagation(); setNav(!nav) }}>☰</button>
          <div className="title">
            {models.length === 0 ? (
              <button className="glass" onClick={() => setSettings(true)}>Choose models</button>
            ) : (
              <label className="picker">
                <select value={model} onChange={(e) => setModel(e.target.value)} aria-label="Model">
                  {models.map((m) => <option key={m.name} value={m.name}>{m.display_name}</option>)}
                </select>
                <span aria-hidden="true">⌄</span>
              </label>
            )}
          </div>
          <button className="glass icon" aria-label="New chat" onClick={(e) => { e.stopPropagation(); fresh() }}>✎</button>
        </header>

        {settings ? (
          <Settings onClose={() => setSettings(false)} onSignOut={onSignOut} onModelsChanged={loadModels} onPasskeysChanged={onPasskeysChanged} />
        ) : (
          <>
            {!hasPasskeys && (
              <div className="banner">Add a passkey to sign in without a password and to put Kestrel on the internet. <button className="glass" onClick={() => setSettings(true)}>Add passkey</button></div>
            )}
            <div className="msgs">
              {msgs.length === 0 && (
                <div className="welcome"><Logo size={56} /><h1>How can I help?</h1></div>
              )}
              {msgs.map((m, i) => (
                <div key={m.id} className={'msg ' + m.role}>
                  {m.role === 'assistant' ? (m.content ? <Markdown text={m.content} /> : busy && i === msgs.length - 1 ? <span className="dots" aria-label="Thinking">●●●</span> : null) : m.content}
                </div>
              ))}
              <div ref={endRef} />
            </div>
            {err && <div className="err center-text" role="alert">{err}</div>}
            <div className="composer">
              <div className="pill">
                <textarea ref={inputRef} rows={1} value={text} placeholder="Message" aria-label="Message" onChange={(e) => setText(e.target.value)}
                  onKeyDown={(e) => { if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); send() } }} />
                {busy
                  ? <button className="send stop" aria-label="Stop" onClick={() => abortRef.current?.abort()}>■</button>
                  : <button className="send" aria-label="Send" onClick={send} disabled={!text.trim() || !model}>↑</button>}
              </div>
            </div>
          </>
        )}
      </main>
    </div>
  )
}
