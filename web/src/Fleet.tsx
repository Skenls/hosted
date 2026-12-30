import { useState } from 'react'
import { ArrowRightLeft, Plus } from 'lucide-react'
import { api, gb, labels, ramLabel, type Space, type NodeInfo, type FleetItem } from './model'

const phase = {
  queued: 'В очереди',
  copy: 'Перенос мира',
  rollback: 'Восстановление',
  cleanup: 'Удаление исходной копии',
  failed: 'Перенос не выполнен',
}
const title = (node: NodeInfo) => node.url.replace(/^https?:\/\//, '') || 'Сервер панели'
type Props = { space: Space; offline: boolean; refresh: () => Promise<void>; connect: () => void }
export function Fleet({ space, offline, refresh, connect }: Props) {
  const nodes = space.nodes || [],
    worlds = space.fleet || []
  const [current, select] = useState(0)
  const [move, setMove] = useState<{ id?: number; target: number }>()
  const [busy, wait] = useState(false)
  const [error, warn] = useState('')
  const selected = nodes.find((n) => n.id === current) || nodes[0]
  if (!selected) return <main>Нет данных об узлах</main>
  const c = selected.capacity
  const items = worlds.filter((w) => w.node === selected.id)
  const targets = nodes.filter((n) => n.id !== selected.id && n.enabled && n.capacity)
  const active = items.filter((w) => ['on', 'starting'].includes(w.stats.state)).length
  const waiting = worlds.filter((w) => w.node == null).length
  async function run(path: string, body: unknown) {
    if (busy) return
    wait(true)
    warn('')
    try {
      await api(path, body)
      setMove(undefined)
      await refresh()
    } catch (e) {
      warn((e as Error).message)
    } finally {
      wait(false)
    }
  }
  function choose(id?: number) {
    setMove({ id, target: targets[0].id })
    warn('')
  }
  function state(w: FleetItem) {
    if (w.phase) return phase[w.phase]
    return labels[w.stats.state]
  }
  const moving = items.some((w) => w.phase && w.phase !== 'failed')
  const chosen = items.find((w) => w.id === move?.id)
  return (
    <main className="fleet">
      <div className="tools">
        <h1>Серверы</h1>
        <div>
          <button className="primary" onClick={connect}>
            <Plus />
            Подключить узел
          </button>
        </div>
      </div>
      <div className="fleet-body">
        <aside aria-label="Игровые узлы">
          {nodes.map((n) => (
            <button
              key={n.id}
              aria-pressed={selected.id === n.id}
              onClick={() => {
                select(n.id)
                setMove(undefined)
                warn('')
              }}
            >
              <i className={!n.enabled ? '' : n.capacity ? 'online' : 'lost'} />
              <span>
                {title(n)}
                <small>
                  {!n.enabled
                    ? 'Запуск отключён'
                    : n.capacity
                      ? 'Ядер на узле · ' + worlds.filter((w) => w.node === n.id).length
                      : 'Нет связи'}
                </small>
              </span>
            </button>
          ))}
          {waiting > 0 && <p>Ожидают первого запуска · {waiting}</p>}
        </aside>
        <section>
          <div className="row">
            <h2>{title(selected)}</h2>
            <button
              disabled={busy || offline}
              onClick={() => run('nodes', { id: selected.id, enabled: !selected.enabled })}
            >
              {selected.enabled ? 'Отключить запуск' : 'Разрешить запуск'}
            </button>
          </div>
          {(offline || error) && (
            <p role="alert">{offline ? 'Нет связи с панелью. Показаны последние данные.' : error}</p>
          )}
          {c ? (
            <div className="meters">
              <div>
                <small>Загрузка CPU</small>
                <strong>{c.usage.toFixed(1)}%</strong>
                <progress value={c.usage} max={100} />
                <small>Всего потоков · {c.cores}</small>
              </div>
              <div>
                <small>Занято и зарезервировано</small>
                <strong>
                  {gb(c.reserved)} из {gb(c.memory)} ГБ
                </strong>
                <progress value={c.reserved} max={c.memory} />
                <small>
                  Для нового ядра до {c.cpu} CPU и {ramLabel(c.ram)}
                </small>
                {c.swap_enabled && <small>Swap: {gb(c.swap_free ?? 0)} из {gb(c.swap_total ?? 0)} ГБ свободно · бюджет RAM {c.physical_budget ?? 0} МБ</small>}
              </div>
              <div>
                <small>Работают</small>
                <strong>
                  {active} из {items.length}
                </strong>
                <progress value={active} max={items.length || 1} />
                <small>Игроков · {items.reduce((sum, w) => sum + (w.stats.players || 0), 0)}</small>
              </div>
            </div>
          ) : (
            <p>
              {selected.enabled
                ? 'Нет ответа от узла. Проверьте адрес и ключ.'
                : 'Новые ядра здесь не запускаются. Работающие можно перенести или остановить.'}
            </p>
          )}
          <div className="row">
            <h3>Ядра на сервере</h3>
            {items.length > 0 && (
              <button disabled={busy || offline || moving || !targets.length} onClick={() => choose()}>
                <ArrowRightLeft />
                Перенести все
              </button>
            )}
          </div>
          {!!items.length && !targets.length && <p>Для переноса нужен ещё один доступный узел.</p>}
          {move && (
            <form
              className="move"
              onSubmit={(e) => {
                e.preventDefault()
                run('migrate', { source: selected.id, target: move.target, id: move.id })
              }}
            >
              <b>
                {move.id ? 'Перенести «' + chosen?.name + '»' : 'Перенести все ядра (' + items.length + ')'}
              </b>
              <label>
                Куда
                <select
                  required
                  value={move.target}
                  onChange={(e) => setMove({ ...move, target: +e.target.value })}
                >
                  {targets.map((t) => (
                    <option key={t.id} value={t.id}>
                      {title(t)} · до {t.capacity!.cpu} CPU и {ramLabel(t.capacity!.ram)}
                    </option>
                  ))}
                </select>
              </label>
              <p>
                Игроки отключатся. Работающие ядра запустятся на новом узле, остальные останутся выключенными.
                После проверки переноса исходные копии удалятся.
              </p>
              <div className="row">
                <button type="button" onClick={() => setMove(undefined)}>
                  Отмена
                </button>
                <button
                  className="primary"
                  disabled={
                    busy || offline || !targets.some((t) => t.id === move.target) || (!!move.id && !chosen)
                  }
                >
                  Начать перенос
                </button>
              </div>
            </form>
          )}
          {!items.length && (
            <p>На этом узле пока нет ядер. Панель выбирает сервер при первом запуске мира.</p>
          )}
          {items.map((w) => (
            <div key={w.id} className="world-row">
              <span className={'thumb art' + w.cover} />
              <div>
                <b>{w.name}</b>
                <small>
                  {w.owner} · {w.cpu} CPU · {ramLabel(w.ram)}
                </small>
              </div>
              <div>
                {state(w)}
                <small>
                  {w.phase
                    ? nodes
                        .filter((n) => n.id === w.target)
                        .map(title)
                        .join('')
                    : w.stats.cpu != null
                      ? (w.stats.cpu / w.cpu).toFixed(1) + '% CPU · ' + gb(w.stats.memory || 0) + ' ГБ'
                      : 'Порт ' + (25564 + w.id)}
                </small>
              </div>
              {w.error && w.phase !== 'failed' ? (
                <button
                  disabled={busy || offline}
                  onClick={() => run('migrate', { source: w.source, target: w.target, id: w.id })}
                >
                  Повторить
                </button>
              ) : (
                <button
                  disabled={busy || offline || !targets.length || !!(w.phase && w.phase !== 'failed')}
                  onClick={() => choose(w.id)}
                >
                  Перенести
                </button>
              )}
              {w.error && <small className="danger">{w.error}</small>}
            </div>
          ))}
        </section>
      </div>
    </main>
  )
}
