export const REPO = 'https://github.com/Dhanuzh/dcode-ai'
export const DESKTOP_REPO = 'https://github.com/Dhanuzh/DCode'

// Points at the Releases page rather than a specific asset filename — each
// electron-builder release bakes its version into the filename
// (DCode-<version>-win-x64.exe), so a hardcoded link would go stale on every
// version bump. GitHub's release page lets visitors pick the right file.
export const DESKTOP_DOWNLOADS = {
  releases: `${DESKTOP_REPO}/releases/latest`,
} as const

export const INSTALL = {
  unix: 'curl -sSL https://raw.githubusercontent.com/Dhanuzh/dcode-ai/main/install.sh | bash',
  windows: 'irm https://raw.githubusercontent.com/Dhanuzh/dcode-ai/main/install.ps1 | iex',
  source: 'cargo build --release && ./target/release/dcode-ai',
  local:
    'curl -sSL https://raw.githubusercontent.com/Dhanuzh/dcode-ai/main/install.sh | DCODE_AI_INSTALL_DIR="$HOME/.local/bin" bash',
} as const

export type Feature = {
  title: string
  body: string
  /** Simple geometric glyph — avoids shipping an icon font. */
  glyph: string
}

export const FEATURES: Feature[] = [
  {
    glyph: '⑃',
    title: 'Three agents race',
    body: '/bestof 3 <task> has three agents do the same task in separate git worktrees, on different models if you like. See the diffs and test results side by side and keep the best one.',
  },
  {
    glyph: '◆',
    title: 'The plan you already pay for',
    body: 'Sign in with Claude, GitHub Copilot, ChatGPT or OpenRouter in the browser, or run a free local model in Ollama or LM Studio. No API keys to paste.',
  },
  {
    glyph: '⌘',
    title: 'Your Claude Code setup works',
    body: 'Plugins, marketplaces, .mcp.json, skills, commands, agents and hooks work unchanged.',
  },
  {
    glyph: '⛨',
    title: 'Asks when it matters',
    body: 'Auto mode runs ordinary steps on its own and compares risky ones with what you asked for. Pushing, publishing and sudo always ask, and the prompt shows what will change.',
  },
  {
    glyph: '◍',
    title: 'It can use your screen',
    body: '/dive looks at your browser or desktop and clicks through it while you watch, type or talk.',
  },
  {
    glyph: '⚡',
    title: 'Fast and small at start',
    body: 'One Rust binary: about 5 ms to start and 13 MB of memory at start. No Electron, no Node.',
  },
  {
    glyph: '▤',
    title: 'Nothing gets lost',
    body: 'Every session is saved. Resume it, rewind files and conversation to an earlier message, or replay it as a GIF.',
  },
  {
    glyph: '⇄',
    title: 'Work together',
    body: '/invite prints one line to send. A teammate joins your live session from any network.',
  },
  {
    glyph: '⌁',
    title: 'Scripts and CI',
    body: 'One-shot prompts, NDJSON and JSON output, scheduled runs, detached sessions, and Zed through ACP.',
  },
]

export type DesktopFeature = { title: string; body: string }

export const DESKTOP_FEATURES: DesktopFeature[] = [
  {
    title: 'Conversation history & search',
    body: 'Every chat is saved locally and searchable — pick up any past conversation exactly where you left it.',
  },
  {
    title: 'Custom assistants & skills',
    body: 'Configure named assistants with their own system prompt, tools and skills, then switch between them per task.',
  },
  {
    title: 'Scheduled tasks',
    body: 'Queue a prompt to run on a cadence — reports, checks or cleanups that fire without the app staying open.',
  },
  {
    title: 'MCP servers',
    body: 'Connect any Model Context Protocol server and use its tools directly from the chat, no extra config file.',
  },
  {
    title: 'Team runtime',
    body: 'Share assistants, skills and settings across a team workspace instead of configuring each machine by hand.',
  },
  {
    title: 'Windows & Linux installers',
    body: 'Native .exe and .deb installers — nothing to run in a browser, no separate runtime to set up first.',
  },
]

export const PROVIDERS = [
  'Claude',
  'GitHub Copilot',
  'ChatGPT plan',
  'OpenRouter',
  'Ollama (local)',
  'LM Studio (local)',
]

/** Frames for the hero terminal: an example of a `/bestof` run. */
export type Frame = { kind: 'user' | 'think' | 'tool' | 'out' | 'text' | 'rule'; text: string }

export const DEMO: Frame[] = [
  { kind: 'user', text: '/bestof 3 add a retry with backoff to the fetch client' },
  { kind: 'tool', text: 'Attempt 1  retry loop in the client' },
  { kind: 'out', text: '1 file  +34 -6   tests passed' },
  { kind: 'tool', text: 'Attempt 2  small wrapper type' },
  { kind: 'out', text: '3 files  +88 -12   tests passed' },
  { kind: 'tool', text: 'Attempt 3  middleware' },
  { kind: 'out', text: '4 files  +120 -9   1 test failed' },
  { kind: 'text', text: 'Attempt 1 is the smallest change and 4xx still fail fast.' },
  { kind: 'user', text: 'keep 1' },
  { kind: 'text', text: 'Merged attempt 1 into main.' },
  { kind: 'rule', text: '3 agents · 1 merged' },
]
