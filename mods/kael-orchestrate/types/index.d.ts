export type Mode = 'on' | 'off'

declare module 'claude-code' {
  interface PluginState {
    'kael-orchestrate': { enabled: boolean; active: boolean; workers: { running: string[]; done: number } }
  }
}
