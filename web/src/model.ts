import schema from '../settings.json'
export type Mod = { source: string; key: string; title: string; desc?: string }
export type User = {
  id: number
  login: string
  admin: boolean
  blocked: boolean
  balance?: number
  count: number
}
export type Stats = {
  transfer?: boolean
  state: 'on' | 'off' | 'starting' | 'error' | 'unknown'
  cpu?: number
  memory?: number
  players?: number
  names?: string[]
}
export type Config = {
  name: string
  cover: number
  loader: string
  version: string
  cpu: number
  ram: number
  mods: Mod[]
  commands?: string[]
  settings: Record<string, string | number | boolean>
}
export type Server = Config & {
  id: number
  direct?: string
  node?: number
  tier?: number
  port: number
  stats: Stats
}
export type Point = { x: number; y: number }
export type Layout = { positions?: Record<string, Point>; widgets?: string[] }
export type Space = {
  disk?: { used: number; limit: number; warning: boolean; error?: string }
  fleet?: FleetItem[]
  nodes?: NodeInfo[]
  versions?: { releases: string[]; recommended: string[] }
  billing?: boolean
  bank?: boolean
  pending?: { url?: string; cents: number }
  me: number
  owner: number
  users: User[]
  servers: Server[]
  layout: Layout
  curse: boolean
}
export const defaults = Object.fromEntries(
  Object.values(schema).flatMap((group) => Object.entries(group).map(([k, v]) => [k, v[1]])),
) as Config['settings']
export const recommended: Mod[] = [
  { source: 'Modrinth', key: 'gvQqBUqZ', title: 'Lithium' },
  { source: 'Modrinth', key: 'uXXizFIs', title: 'FerriteCore' },
  { source: 'Modrinth', key: 'P7dR8mSH', title: 'Fabric API' },
]
export function blank(): Config {
  return {
    name: '',
    cover: 0,
    version: '1.21.1',
    loader: 'Paper',
    cpu: 2,
    ram: 4,
    settings: { ...defaults },
    mods: [],
  }
}
export const labels = {
  on: 'В сети',
  off: 'Выключен',
  starting: 'Запускается',
  error: 'Ошибка',
  unknown: 'Нет связи',
}
export const demo: Space = {
  me: 0,
  owner: 0,
  users: [{ id: 0, login: 'Демо', admin: false, blocked: false, count: 3 }],
  curse: false,
  layout: {},
  servers: [
    {
      ...blank(),
      name: 'Oak Valley',
      id: 1,
      port: 25565,
      stats: { state: 'on', players: 12, cpu: 68, memory: 2458 },
    },
    {
      ...blank(),
      name: 'Sakura SMP',
      id: 2,
      port: 25566,
      cover: 1,
      loader: 'Fabric',
      mods: recommended,
      settings: { ...defaults, MAX_PLAYERS: 30 },
      ram: 6,
      stats: { state: 'on', players: 6, cpu: 38, memory: 1843 },
    },
    {
      ...blank(),
      name: 'Frost Peak',
      id: 3,
      port: 25567,
      cover: 2,
      loader: 'Forge',
      version: '1.20.1',
      stats: { state: 'off' },
    },
  ],
}
export async function api<T = unknown>(path: string, data?: unknown): Promise<T> {
  const res = await fetch(
    '/api/' + path,
    data === undefined
      ? {}
      : {
          method: 'POST',
          headers: {
            'X-Hosted': '1',
            'Content-Type': data instanceof File ? 'application/octet-stream' : 'application/json',
          },
          body: data instanceof File ? data : JSON.stringify(data),
        },
  )
  const body = await res.json().catch(() => ({ error: 'Панель не ответила' }))
  if (!res.ok || body.error) throw new Error(body.error || 'Ошибка сервера')
  return body
}
export function local(): Space {
  return JSON.parse(localStorage.getItem('hosted-demo') || 'null') || demo
}
export const gb = (mb: number) => (mb / 1024).toLocaleString('ru', { maximumFractionDigits: 1 })
export type NodeInfo = {
  id: number
  url: string
  enabled: boolean
  capacity?: {
    cpu: number
    ram: number
    load: number
    cores: number
    memory: number
    usage: number
    reserved: number
    swap_enabled?: boolean
    swap_total?: number
    swap_free?: number
    physical_budget?: number
    swap_budget?: number
  }
}
export const money = (cents = 0) => '$' + (cents / 100).toFixed(2)
export const RAM_OPTIONS = [0.25, 0.5, 1, 2, 3, 4, 5, 6, 7, 8]
export const CPU_OPTIONS = [0.25, 0.5, 1, 1.25, 1.5, 2, 3, 4]
export const ramLabel = (ram: number) => ram < 1 ? `${ram * 1024} МБ` : `${ram.toLocaleString('ru')} ГБ`
export const rate = (c: Config) => Math.round(375 * c.cpu) + Math.round(187.5 * c.ram)
export type FleetItem = Pick<Server, 'id' | 'port' | 'name' | 'cover' | 'node' | 'ram' | 'cpu' | 'stats'> & {
  owner: string
  phase?: 'queued' | 'copy' | 'cleanup' | 'rollback' | 'failed'
  error?: string
  source?: number
  target?: number
}
