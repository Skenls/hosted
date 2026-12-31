import { useEffect, useRef, useState, type PointerEvent, type ReactNode } from 'react'
import {
  Move,
  List,
  Users,
  MemoryStick,
  Cpu,
  Play,
  Square,
  Ellipsis,
  Plus,
  Minus,
  Hand,
  MousePointer2,
  Scan,
  RotateCcw,
  GripVertical,
  X,
  Clock3,
  Box,
} from 'lucide-react'
import { gb, labels, type Space, type Layout, type Point, type Server } from './model'
export const widgets: Record<string, string> = {
  players: 'Игроки онлайн',
  cpu: 'Процессор',
  ram: 'Оперативная память',
  clock: 'Часы',
  running: 'Активные ядра',
}
export const initial = ['players', 'cpu', 'ram']
export function Face({ i = 0 }: { i?: number }) {
  const skin = ['#edb084', '#fac698', '#cf8c63', '#ffd6b5', '#edbf97', '#e9a47e', '#f3c39c', '#dea175'][i % 8]
  const hair = ['#55352a', '#e3a238', '#222938', '#a74422', '#6546a7', '#226062', '#ee93a1', '#533c32'][i % 8]
  return (
    <svg className="face" viewBox="0 0 8 8" shapeRendering="crispEdges" aria-hidden>
      <path fill={skin} d="M0 0H8V8H0Z" />
      <path fill={hair} d={i % 2 ? 'M0 0H8V5H7V3H4V2H3V3H1V6H0Z' : 'M0 0H8V4H7V3H5V2H4V3H2V2H1V4H0Z'} />
      <path fill="#fff" d="M1 4H3V5H1ZM5 4H7V5H5Z" />
      <path fill={['#3458a8', '#34704c', '#302950'][i % 3]} d="M2 4H3V5H2ZM5 4H6V5H5Z" />
      <path fill="#000" opacity=".17" d="M3 5H5V6H3Z" />
      <path fill={i % 3 ? '#ac5850' : '#65362c'} d={i % 3 ? 'M3 6H5V7H3Z' : 'M2 6H3V7H5V6H6V8H2Z'} />
    </svg>
  )
}
export function Status({ s }: { s: Server }) {
  return (
    <span className={'status ' + s.stats.state}>
      <i />
      {labels[s.stats.state]}
    </span>
  )
}
type Actions = { open: (s: Server) => void; power: (s: Server) => void; menu: (s: Server) => void }
function Card({ s, open, power, menu }: Actions & { s: Server }) {
  const st = s.stats,
    off = ['off', 'error'].includes(st.state)
  return (
    <article className="card">
      <div className={'banner art' + s.cover}>
        <Status s={s} />
        <button className="round" title={'Меню ' + s.name} onClick={() => menu(s)}>
          <Ellipsis />
        </button>
      </div>
      <div className="body">
        <div className="row">
          <button className="title" onClick={() => open(s)}>
            <strong>{s.name}</strong>
            <span>
              {s.loader} <b className="dot" /> {s.version}
            </span>
          </button>
          <button
            className={'power ' + (off ? 'play' : 'stop')}
            disabled={st.state === 'unknown'}
            title={(off ? 'Запустить ' : 'Остановить ') + s.name}
            onClick={() => power(s)}
          >
            {off ? <Play /> : <Square />}
          </button>
        </div>
        <div className="values">
          <span title="Игроки">
            <Users />
            {st.players ?? (off ? 0 : '—')}
            <small>/{s.settings.MAX_PLAYERS}</small>
          </span>
          <span title="Загрузка процессора">
            <Cpu />
            {st.cpu == null ? (off ? '0%' : '—') : Math.round(st.cpu / s.cpu) + '%'}
          </span>
          <span title="Занято памяти">
            <MemoryStick />
            {st.memory == null ? (off ? '0' : '—') : gb(st.memory)} ГБ
          </span>
        </div>
      </div>
    </article>
  )
}
function Plot({ values, color }: { values: number[]; color: string }) {
  const id = 'fill' + color
  const p = values
    .slice(-36)
    .map((v, i, arr) => [(i * 320) / Math.max(1, arr.length - 1), 58 - (54 * Math.min(100, v)) / 100])
  if (p.length < 2) return <small>График появится после второго замера</small>
  let d = 'M' + p[0].join(' ')
  p.slice(1).forEach(([x, y], i) => {
    const [a, b] = p[i],
      m = (x + a) / 2
    d += ' C' + [m, b, m, y, x, y].join(' ')
  })
  return (
    <svg
      viewBox="0 0 320 60"
      preserveAspectRatio="none"
      className={'chart ' + color}
      aria-label="Последние замеры, шкала от 0 до 100%"
    >
      <defs>
        <linearGradient id={id} x2="0" y2="1">
          <stop stopColor="currentColor" stopOpacity=".25" />
          <stop offset="1" stopColor="currentColor" stopOpacity=".01" />
        </linearGradient>
      </defs>
      <path d={d + ' V60 H0 Z'} fill={'url(#' + id + ')'} />
      <path d={d} stroke="currentColor" vectorEffect="non-scaling-stroke" strokeWidth="2.4" fill="none" />
    </svg>
  )
}
const cpuDemo = [
  14, 18, 14, 19, 30, 26, 30, 17, 22, 18, 25, 24, 43, 60, 55, 33, 30, 39, 42, 37, 29, 25, 32, 28, 40, 52, 48,
  59, 49, 38, 33, 40, 29, 25, 33,
]
const ramDemo = [
  18, 25, 26, 24, 31, 34, 32, 28, 38, 47, 45, 53, 64, 59, 57, 51, 48, 55, 48, 42, 38, 40, 46, 43, 53, 56, 52,
  47, 46, 41, 37, 35, 39,
]
function Widget({ kind, space, hide }: { kind: string; space: Space; hide: () => void }) {
  const all = space.servers,
    online = all.filter((s) => s.stats.state === 'on')
  const sum = (f: (s: Server) => number) => all.reduce((a, s) => a + f(s), 0)
  const cpu = Math.round(
    sum((s) => s.stats.cpu || 0) /
      Math.max(
        sum((s) => s.cpu),
        1,
      ),
  )
  const mem = sum((s) => s.stats.memory || 0),
    cap = sum((s) => s.ram + (space.me ? 0.75 : 0)),
    players = sum((s) => s.stats.players || 0)
  const now = kind === 'cpu' ? cpu : (100 * mem) / Math.max(1, cap * 1024)
  const [history, setHistory] = useState<number[]>(space.me ? [] : kind === 'cpu' ? cpuDemo : ramDemo)
  useEffect(() => {
    if (kind === 'ram' || kind === 'cpu') setHistory((old) => [...old.slice(-35), now])
  }, [kind, space.servers])
  const [time, tick] = useState(new Date())
  useEffect(() => {
    if (kind === 'clock') {
      const t = setInterval(() => tick(new Date()), 1000)
      return () => clearInterval(t)
    }
  }, [kind])
  const Icon = { players: Users, cpu: Cpu, ram: MemoryStick, clock: Clock3, running: Box }[kind]!
  const missing = all.some((s) => s.stats.state === 'unknown' || s.stats.state === 'starting')
  return (
    <section className={'widget ' + kind}>
      <div className="row">
        <Icon />
        {widgets[kind]}
        <button className="quiet remove" title={'Скрыть ' + widgets[kind]} onClick={hide}>
          <X size={16} />
        </button>
      </div>
      {kind === 'clock' ? (
        <>
          <strong>{time.toLocaleTimeString('ru')}</strong>
          <span>{time.toLocaleDateString('ru', { day: 'numeric', month: 'long', weekday: 'long' })}</span>
        </>
      ) : kind === 'running' ? (
        <>
          <strong>
            {online.length} <small>из {all.length}</small>
          </strong>
          <span>{online.map((s) => s.name).join(', ') || 'Нет активных ядер'}</span>
        </>
      ) : missing ? (
        <p>Ждём данные от сервера</p>
      ) : kind === 'players' ? (
        <>
          <strong>
            {players} <small>/ {sum((s) => Number(s.settings.MAX_PLAYERS))}</small>
          </strong>
          <div className="faces">
            {Array.from({ length: Math.min(players, 6) }, (_, i) => (
              <Face key={i} i={i} />
            ))}
            {players > 6 && <b>+{players - 6}</b>}
            {!players && <small>Пока никто не зашёл</small>}
          </div>
        </>
      ) : (
        <>
          <strong>
            {kind === 'cpu' ? (
              cpu + '%'
            ) : (
              <>
                {gb(mem)} <small>/ {gb(cap * 1024)} ГБ</small>
              </>
            )}
          </strong>
          <Plot color={kind} values={history} />
        </>
      )}
    </section>
  )
}
type Props = Actions & { space: Space; save: (layout: Layout) => void; add: () => void }
export function Desktop({ space, save, add, ...actions }: Props) {
  const ref = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(() => document.documentElement.clientWidth),
    [zoom, scale] = useState(1),
    [pan, setPan] = useState<Point>({ x: 0, y: 0 }),
    [hand, tool] = useState(false)
  const [active, front] = useState(''),
    [drag, move] = useState<{ key: string; point: Point } | null>(null)
  useEffect(() => {
    const obs = new ResizeObserver(([e]) => setWidth(e.contentRect.width))
    obs.observe(ref.current!)
    return () => obs.disconnect()
  }, [])
  const [free, freeMode] = useState(false)
  const [narrow, setNarrow] = useState(() => matchMedia('(max-width: 980px)').matches)
  useEffect(() => {
    const media = matchMedia('(max-width: 980px)')
    const update = () => {
      setNarrow(media.matches)
      freeMode(false)
      reset()
    }
    media.addEventListener('change', update)
    return () => media.removeEventListener('change', update)
  }, [])
  const mobile = narrow && !free
  const area = narrow && free ? 1120 : width
  const cols = mobile ? 1 : area < 960 ? 2 : 3,
    gap = mobile ? 16 : 22
  const w = (area - gap * (cols - 1)) / cols
  const { layout, servers } = space
  const list = (layout.widgets || initial).filter((k) => Object.hasOwn(widgets, k))
  const positions = layout.positions || {}
  const dimension = (v: number) => (Number.isFinite(v) ? v : 0)
  function place(key: string, point: Point) {
    save({ ...layout, positions: { ...positions, [key]: point } })
  }
  function start(e: PointerEvent<HTMLDivElement>, key: string, origin: Point) {
    if (mobile || e.button !== 0 || (e.target as Element).closest('button:not(.grip)')) return
    if (hand && key) return
    e.stopPropagation()
    const el = e.currentTarget,
      x = e.clientX,
      y = e.clientY
    if (key) front(key)
    el.setPointerCapture(e.pointerId)
    const delta = (ev: globalThis.PointerEvent) => ({
      x: origin.x + (ev.clientX - x) / (key ? zoom : 1),
      y: origin.y + (ev.clientY - y) / (key ? zoom : 1),
    })
    el.onpointermove = (ev) => {
      if (key) move({ key, point: delta(ev) })
      else setPan(delta(ev))
    }
    el.onlostpointercapture = () => {
      el.onpointermove = null
      el.onpointerup = null
      move(null)
    }
    el.onpointerup = (ev) => {
      if (key && (ev.clientX !== x || ev.clientY !== y)) place(key, delta(ev))
    }
  }
  const rows = Math.ceil(servers.length / cols)
  const serverStep = 286 + gap,
    widgetStep = 166 + gap
  const occupied: { x: number; y: number; h: number }[] = []
  function tile(key: string, i: number, base: number, step: number, child: ReactNode) {
    let p = { x: (i % cols) * (w + gap), y: base + Math.floor(i / cols) * step }
    if (!mobile && positions[key]) p = { x: dimension(positions[key].x), y: dimension(positions[key].y) }

    occupied.push({ ...p, h: step - gap })
    const point = drag?.key === key ? drag.point : p
    return (
      <div
        key={key}
        className="tile"
        style={mobile ? {} : { width: w, left: point.x, top: point.y, zIndex: active === key ? 2 : 1 }}
        onPointerDown={(e) => start(e, key, p)}
      >
        <button
          className="grip"
          title="Переместить стрелками"
          onKeyDown={(e) => {
            const n = e.shiftKey ? 40 : 10
            const d: Record<string, number[]> = {
              ArrowLeft: [-n, 0],
              ArrowRight: [n, 0],
              ArrowUp: [0, -n],
              ArrowDown: [0, n],
            }
            if (d[e.key]) {
              e.preventDefault()
              front(key)
              place(key, { x: p.x + d[e.key][0], y: p.y + d[e.key][1] })
            }
          }}
        >
          <GripVertical />
        </button>
        {child}
      </div>
    )
  }
  function reset() {
    setPan({ x: 0, y: 0 })
    scale(1)
    tool(false)
  }
  const cards = servers.map((s, i) => tile('s' + s.id, i, 0, serverStep, <Card s={s} {...actions} />))
  const openSlot = cols === 2 && servers.length % 2 === 1
  const board = list.map((k, i) =>
    tile(
      k,
      openSlot ? (i === 0 ? 1 : i - 1) : i,
      (rows - (openSlot && i === 0 ? 1 : 0)) * serverStep,
      widgetStep,
      <Widget
        kind={k}
        space={space}
        hide={() => save({ ...layout, widgets: list.filter((x) => x !== k) })}
      />,
    ),
  )
  return (
    <>
      {narrow && (
        <button
          className="mobileMode"
          aria-label={free ? "Список" : "Холст"}
          onClick={() => {
            freeMode(!free)
            reset()
            if (!free) scale(width / 1120)
          }}
        >
          {free ? (
            <>
              <List />
              Список
            </>
          ) : (
            <>
              <Move />
              Холст
            </>
          )}
        </button>
      )}
      <div
        className={'desktop ' + (mobile ? 'stack ' : '') + (hand ? 'panning' : '')}
        ref={ref}
        onPointerDown={(e) => start(e, '', pan)}
      >
        {!servers.length && (
          <button className="empty" onClick={add}>
            <span className="art0" aria-hidden />
            <Box />
            Создать первое ядро
          </button>
        )}
        <div
          className="layer"
          style={
            mobile
              ? {}
              : {
                  transform: 'translate(' + pan.x + 'px,' + pan.y + 'px) scale(' + zoom + ')',
                  height: Math.max(0, ...occupied.map((o) => o.y + o.h)),
                }
          }
        >
          {cards}
          {board}
        </div>
      </div>
      {!mobile && (
        <div className="dock">
          <button className={!hand ? 'selected' : ''} title="Перемещать объекты" onClick={() => tool(false)}>
            <MousePointer2 />
          </button>
          <button className={hand ? 'selected' : ''} title="Двигать холст" onClick={() => tool(true)}>
            <Hand />
          </button>
          <i />
          <button title="Уменьшить" disabled={zoom <= 0.2} onClick={() => scale(Math.max(0.2, zoom - 0.1))}>
            <Minus />
          </button>
          <button title="Исходный масштаб" onClick={reset}>
            {Math.round(zoom * 100)}%
          </button>
          <button title="Увеличить" disabled={zoom >= 1.5} onClick={() => scale(Math.min(1.5, zoom + 0.1))}>
            <Plus />
          </button>
          <i />
          <button
            title="Показать все"
            onClick={() => {
              const x = Math.min(0, ...occupied.map((o) => o.x)),
                y = Math.min(0, ...occupied.map((o) => o.y))
              const z = Math.min(
                1,
                width / (Math.max(width, ...occupied.map((o) => o.x + w)) - x),
                Math.max(300, window.innerHeight - 275) /
                  (Math.max(1, ...occupied.map((o) => o.y + o.h)) - y),
              )
              scale(z)
              setPan({ x: -x * z, y: -y * z })
            }}
          >
            <Scan />
          </button>
          <button
            title="Выровнять по сетке"
            onClick={() => {
              reset()
              save({ ...layout, positions: {} })
            }}
          >
            <RotateCcw />
          </button>
        </div>
      )}
    </>
  )
}
