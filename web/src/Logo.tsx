// The Kestrel mark. Keep in sync with public/favicon.svg and the tray icon in server/src/tray.rs.
export function Logo({ size = 28 }: { size?: number }) {
  return (
    <svg className="logo" width={size} height={size} viewBox="0 0 64 64" role="img" aria-label="Kestrel">
      <path fill="currentColor" d="M32 4C35.5 6 37 11 37 16C44 13 57 20 61 38C54 35 46 35 39 33C39 40 38 45 38 48C41 52 42 56 41 61C38 58 35 56 32 54C29 56 26 58 23 61C22 56 23 52 26 48C26 45 25 40 25 33C18 35 10 35 3 38C7 20 20 13 27 16C27 11 28.5 6 32 4Z" />
    </svg>
  )
}
