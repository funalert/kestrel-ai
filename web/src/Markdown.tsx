import { memo, useState, type ReactNode } from 'react'
import ReactMarkdown from 'react-markdown'
import remarkGfm from 'remark-gfm'

function CodeBlock({ children }: { children: ReactNode }) {
  const [copied, setCopied] = useState(false)
  const text = String((children as any)?.props?.children ?? '')
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text)
      setCopied(true)
      setTimeout(() => setCopied(false), 1500)
    } catch { /* clipboard can be blocked on plain http */ }
  }
  return (
    <div className="code">
      <button className="copy" onClick={copy}>{copied ? 'Copied' : 'Copy'}</button>
      <pre>{children}</pre>
    </div>
  )
}

export const Markdown = memo(function Markdown({ text }: { text: string }) {
  return (
    <ReactMarkdown remarkPlugins={[remarkGfm]} components={{ pre: ({ children }) => <CodeBlock>{children}</CodeBlock>, a: (p) => <a {...p} target="_blank" rel="noreferrer noopener" /> }}>
      {text}
    </ReactMarkdown>
  )
})
