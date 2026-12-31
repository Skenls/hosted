import { useEffect, useState } from 'react'
import {
  Box,
  Layers,
  Boxes,
  Plus,
  X,
  Check,
  Search,
  Upload,
  ChevronRight,
  Mountain,
  Trees,
  Snowflake,
} from 'lucide-react'
import releases from '../releases.json'
import { api, type Space, money, rate, blank, recommended, RAM_OPTIONS, CPU_OPTIONS, ramLabel, type Config, type Mod, type Server } from './model'
import schema from '../settings.json'

function Catalog({
  c,
  change,
  guest,
  curse,
}: {
  c: Config
  change: (mods: Mod[]) => void
  guest: boolean
  curse: boolean
}) {
  const [source, select] = useState('Modrinth'),
    [q, query] = useState(''),
    [results, list] = useState<Mod[]>([]),
    [message, say] = useState('')
  const available = source === 'Modrinth' || curse
  useEffect(() => {
    let current = true
    if (!available) return
    say('Ищем совместимые версии…')
    const timer = setTimeout(async () => {
      try {
        const mods = guest
          ? recommended.filter(
              (m) =>
                c.loader === 'Fabric' &&
                releases.recommended.includes(c.version) &&
                m.title.toLowerCase().includes(q.toLowerCase()),
            )
          : await api<Mod[]>(
              'search?' + new URLSearchParams({ q, source, version: c.version, loader: c.loader }),
            )
        if (current) {
          list(mods)
          say(mods.length ? '' : 'Совместимых модов не найдено')
        }
      } catch (e) {
        if (current) say((e as Error).message)
      }
    }, 300)
    return () => {
      current = false
      clearTimeout(timer)
    }
  }, [q, source, c.version, c.loader])
  if (['Paper', 'Vanilla'].includes(c.loader))
    return <p>Для модов создайте ядро с Fabric, Forge или NeoForge.</p>
  return (
    <>
      <div className="row">
        <h3>В сборке ({c.mods.length})</h3>
        <small>
          {c.loader} {c.version}
        </small>
      </div>
      <div className="chips">
        {c.mods.map((m) => (
          <button
            key={m.source + m.key}
            onClick={() => change(c.mods.filter((i) => i !== m))}
            title={'Убрать ' + m.title}
          >
            {m.title}
            <X size={14} />
          </button>
        ))}
      </div>
      <p>
        {guest
          ? 'В деморежиме доступны примеры для Fabric 1.21.1. Войдите для поиска по каталогам.'
          : 'Проверьте зависимости на странице мода и добавьте их отдельно. Скачивание начнётся при сохранении.'}
      </p>
      <div className="tabs">
        {['Modrinth', 'CurseForge'].map((s) => (
          <button key={s} onClick={() => select(s)} className={source === s ? 'chosen' : ''}>
            {s}
          </button>
        ))}
      </div>
      {!available ? (
        <p>Администратор ещё не подключил CurseForge.</p>
      ) : (
        <>
          <label className="search">
            <Search />
            <input placeholder="Найти мод" value={q} onChange={(e) => query(e.target.value)} />
          </label>
          {message ? (
            <p>{message}</p>
          ) : (
            results.map((m) => {
              const added = c.mods.some((x) => x.key === m.key && x.source === source)
              return (
                <div key={m.key} className="entry">
                  <div>
                    <b>{m.title}</b>
                    <small>{m.desc}</small>
                    {!guest && (
                      <a
                        href={
                          m.source === 'Modrinth'
                            ? 'https://modrinth.com/mod/' + m.key
                            : 'https://www.curseforge.com/projects/' + m.key
                        }
                        target="_blank"
                        rel="noreferrer"
                      >
                        Страница мода
                      </a>
                    )}
                  </div>
                  <button
                    disabled={added}
                    onClick={() => change([...c.mods, { key: m.key, title: m.title, source }])}
                  >
                    {added ? <Check /> : <Plus />}
                    {added ? 'Добавлен' : 'Добавить'}
                  </button>
                </div>
              )
            })
          )}
        </>
      )}
    </>
  )
}
const commands = [
  ['tp', 'Телепортация', 'Можно перемещать себя и других игроков. Включает /teleport.'],
  ['time', 'Время', 'Узнать или изменить время суток.'],
  ['weather', 'Погода', 'Включить дождь, грозу или ясную погоду.'],
  ['seed', 'Сид', 'Узнать сид этого мира.'],
  ['spawnpoint', 'Возрождение', 'Назначить точку возрождения себе или другому игроку.'],
  ['locate', 'Поиск', 'Найти координаты биомов и построек.'],
  ['gamemode', 'Режим игры', 'Можно включить творческий режим себе и другим.'],
]
type Props = {
  space: Space
  server?: Server
  admin: boolean
  guest: boolean
  curse: boolean
  mods: boolean
  busy: boolean
  submit: (c: Config, file?: File) => void
}
export default function Editor({ space, server, admin, guest, curse, mods, busy, submit }: Props) {
  const [c, set] = useState<Config>(server || blank),
    [tab, show] = useState(mods ? 'Моды' : 'Сборка')
  const [file, pick] = useState<File>(),
    [warning, warn] = useState('')
  const patch = (p: Partial<Config>) => set({ ...c, ...p })
  const versions = space.versions || releases
  const canRecommend = versions.recommended.includes(c.version)
  const preset = ['Paper', 'Vanilla'].includes(c.loader)
    ? 0
    : c.loader === 'Fabric' &&
        canRecommend &&
        c.mods.length === 3 &&
        recommended.every((m) => c.mods.some((x) => x.key === m.key && x.source === m.source))
      ? 2
      : 1
  const nodes = (space.nodes || [])
    .filter((n) => n.enabled && (server?.node == null || n.id === server.node))
    .flatMap((n) => (n.capacity ? [n.capacity] : []))
    .filter((n) => n.cpu && n.ram)
  const maxCpu = guest ? 4 : Math.max(0, ...nodes.map((n) => n.cpu))
  const maxRam = guest ? 8 : Math.max(0, ...nodes.filter((n) => n.cpu >= c.cpu).map((n) => n.ram))
  const fits = c.cpu <= maxCpu && c.ram <= maxRam
  const charge = server ? 0 : [1000, 2500, 700][preset]
  const selected = c.commands || []
  const [major, minor] = c.version.split('.').map(Number)
  const grants = major > 1 || minor >= 13
  function supportsNeo(version: string) {
    const [major, minor, patchVersion] = version.split('.').map(Number)
    return major > 1 || minor > 20 || (minor === 20 && patchVersion >= 2)
  }
  const neo = supportsNeo(c.version)
  const group = schema[tab as keyof typeof schema]
  function engine(p: Partial<Config>) {
    if (
      (c.mods.length || file) &&
      !window.confirm('При смене версии или загрузчика список модов будет заменён. Продолжить?')
    )
      return
    pick(undefined)
    patch({ mods: [], commands: [], ...p })
  }
  function save() {
    if (!c.name.trim()) {
      show('Сборка')
      warn('Введите название ядра')
      return
    }
    if (file && (!file.name.endsWith('.jar') || file.size > 64 * 1024 * 1024)) {
      warn('Выберите JAR до 64 МБ')
      return
    }
    if (c.mods.length && file && c.mods.some((m) => m.title === file.name)) {
      warn('Такой файл уже есть в сборке')
      return
    }
    warn('')
    submit(c, file)
  }
  return (
    <>
      <div className="tabs sections">
        {['Сборка', 'Моды', ...Object.keys(schema), 'Разрешённые команды'].map((t) => (
          <button key={t} className={tab === t ? 'chosen' : ''} onClick={() => show(t)}>
            {t}
          </button>
        ))}
      </div>
      <div className="scroll" key={tab}>
        {tab === 'Сборка' ? (
          <>
            <label>
              Название
              <input
                value={c.name}
                onChange={(e) => {
                  patch({ name: e.target.value })
                  warn('')
                }}
                placeholder="Например, Берёзовая роща"
                maxLength={36}
              />
            </label>
            <h3>Обложка</h3>
            <div className="covers">
              {['Долина', 'Сакура', 'Снежные горы'].map((title, i) => (
                <button
                  key={i}
                  title={title}
                  className={'art' + i + (c.cover === i ? ' picked' : '')}
                  onClick={() => patch({ cover: i })}
                >
                  {c.cover === i && <Check />}
                </button>
              ))}
            </div>
            {server ? (
              <p>
                {c.loader} {c.version}
              </p>
            ) : (
              <>
                <h3>Ядро</h3>
                <div className="presets">
                  {[Box, Layers, Boxes].slice(0, canRecommend ? 3 : 2).map((Icon, i) => (
                    <button
                      className={preset === i ? 'chosen' : ''}
                      key={i}
                      onClick={() => {
                        if (i !== preset)
                          engine(
                            i === 2
                              ? { loader: 'Fabric', mods: recommended }
                              : { loader: i ? 'Fabric' : 'Paper' },
                          )
                      }}
                    >
                      <Icon />
                      {['Лёгкое', 'Модовое', 'Рекомендуемое'][i]}
                      <small>{['Без модов', 'Свой набор модов', 'Fabric + 3 мода'][i]}</small>
                    </button>
                  ))}
                </div>
                {preset === 2 && (
                  <p>
                    Fabric API, Lithium и FerriteCore для Minecraft {c.version}. Список можно изменить во
                    вкладке «Моды».
                  </p>
                )}
                <div className="formgrid">
                  <label>
                    Версия Minecraft
                    <select
                      value={c.version}
                      onChange={(e) => {
                        const version = e.target.value
                        engine({
                          version,
                          loader:
                            c.loader === 'NeoForge' && !supportsNeo(version)
                              ? 'Fabric'
                              : c.loader === 'Paper' && /^1\.([0-7])($|\.)/.test(version)
                                ? 'Vanilla'
                                : c.loader,
                          mods: preset === 2 && versions.recommended.includes(version) ? recommended : [],
                        })
                      }}
                    >
                      {versions.releases.map((v) => (
                        <option key={v}>{v}</option>
                      ))}
                    </select>
                  </label>
                  <label>
                    Загрузчик
                    <select value={c.loader} onChange={(e) => engine({ loader: e.target.value })}>
                      {(preset
                        ? ['Fabric', 'Forge', ...(neo ? ['NeoForge'] : [])]
                        : ['Paper', 'Vanilla']
                      ).map((l) => (
                        <option key={l}>{l}</option>
                      ))}
                    </select>
                  </label>
                </div>
              </>
            )}
            <div className="formgrid">
              {(['ram', 'cpu'] as const).map((k) => (
                <label key={k}>
                  <span className="row">
                    {k === 'ram' ? 'Память' : 'Потоки CPU'}
                    <b>
                      {k === 'ram' ? ramLabel(c.ram) : c.cpu.toLocaleString('ru')}
                    </b>
                  </span>
                  <select
                    value={c[k]}
                    onChange={(e) => {
                      const value = Number(e.target.value)
                      if (k === 'cpu' && !guest) {
                        const available = Math.max(0, ...nodes.filter((n) => n.cpu >= value).map((n) => n.ram))
                        const ram = RAM_OPTIONS.filter((r) => r <= Math.min(c.ram, available)).at(-1) ?? c.ram
                        patch({ cpu: value, ram })
                      } else patch({ [k]: value })
                    }}
                  >
                    {(k === 'ram' ? RAM_OPTIONS : CPU_OPTIONS).map((v) => (
                      <option key={v} value={v} disabled={v > (k === 'ram' ? maxRam : maxCpu)}>
                        {k === 'ram' ? ramLabel(v) : v.toLocaleString('ru')}
                      </option>
                    ))}
                  </select>
                </label>
              ))}
            </div>
            {c.ram < 1 && <p>256 и 512 МБ подходят не всем версиям Minecraft. Новым и модовым сборкам может потребоваться больше памяти.</p>}
            {nodes.some((n) => n.swap_enabled && n.cpu >= c.cpu && n.ram >= c.ram && c.ram * 1024 + 768 > (n.physical_budget ?? 0)) && (
              <p>Выбранное ядро может использовать swap на диске. Это заметно медленнее ОЗУ и может снижать TPS.</p>
            )}
            {!fits && (
              <p role="alert">
                {maxCpu
                  ? 'Уменьшите CPU или память. Выбранные ресурсы сейчас недоступны.'
                  : 'Нет свободных игровых узлов.'}
              </p>
            )}
            <button className="line" onClick={() => show('Мир')}>
              Настроить мир <ChevronRight />
            </button>
          </>
        ) : tab === 'Разрешённые команды' ? (
          grants ? (
            <>
              <h3>Доступны всем игрокам</h3>
              <p>
                Разрешения действуют с нового запуска. Права оператора игрокам не нужны. Плагины и моды могут
                вводить свои ограничения.
              </p>
              {commands.map(([cmd, title, desc]) => (
                <label key={cmd} className="toggle grant">
                  <span>
                    <b>/{cmd}</b> {title}
                    <small>{desc}</small>
                  </span>
                  <input
                    type="checkbox"
                    checked={selected.includes(cmd)}
                    onChange={(e) =>
                      patch({
                        commands: e.target.checked ? [...selected, cmd] : selected.filter((s) => s !== cmd),
                      })
                    }
                  />
                </label>
              ))}
            </>
          ) : (
            <p>Разрешения для отдельных команд доступны с Minecraft 1.13.</p>
          )
        ) : tab === 'Моды' ? (
          <>
            {admin && preset !== 0 && (
              <label className="file">
                <Upload />
                {file?.name || 'Добавить JAR с компьютера'}
                <input type="file" accept=".jar" onChange={(e) => pick(e.target.files?.[0])} />
              </label>
            )}
            {file && <button onClick={() => pick(undefined)}>Убрать файл</button>}
            <Catalog c={c} change={(mods) => patch({ mods })} guest={guest} curse={curse} />
          </>
        ) : (
          <>
            {!server && tab === 'Мир' && (
              <>
                <div className="presets">
                  {[Trees, Mountain, Snowflake].map((Icon, i) => (
                    <button
                      key={i}
                      className={
                        c.settings.LEVEL_TYPE ===
                        ['minecraft:normal', 'minecraft:amplified', 'minecraft:flat'][i]
                          ? 'chosen'
                          : ''
                      }
                      onClick={() =>
                        patch({
                          settings: {
                            ...c.settings,
                            LEVEL_TYPE: ['minecraft:normal', 'minecraft:amplified', 'minecraft:flat'][i],
                          },
                        })
                      }
                    >
                      <Icon />
                      {['Обычный', 'Рельефный', 'Плоский'][i]}
                    </button>
                  ))}
                </div>
                <p>Сид, генерацию и хардкор можно выбрать только при создании ядра.</p>
              </>
            )}
            <div className="formgrid">
              {tab === 'Сервер' && c.settings.ONLINE_MODE === false && (
                <p className="risk">
                  Без проверки аккаунта можно войти под чужим ником, в том числе под ником оператора. UUID и
                  инвентарь игрока могут измениться. Проверка защищённого профиля отключится.
                </p>
              )}
              {Object.entries(group).map(([k, spec]) => {
                if (
                  server &&
                  ['SEED', 'LEVEL_TYPE', 'GENERATOR_SETTINGS', 'GENERATE_STRUCTURES', 'HARDCORE'].includes(k)
                )
                  return null
                const [label, def, option, max] = spec as [
                    string,
                    unknown,
                    number | Record<string, string>,
                    number,
                  ],
                  v = c.settings[k]
                const update = (value: string | boolean | number) =>
                  patch({ settings: { ...c.settings, [k]: value } })
                if (typeof def === 'boolean')
                  return (
                    <label className="toggle" key={k}>
                      {label}
                      <input
                        type="checkbox"
                        disabled={k === 'ENFORCE_SECURE_PROFILE' && c.settings.ONLINE_MODE === false}
                        checked={
                          k === 'ENFORCE_SECURE_PROFILE' && c.settings.ONLINE_MODE === false ? false : !!v
                        }
                        onChange={(e) => update(e.target.checked)}
                      />
                    </label>
                  )
                if (typeof option === 'object')
                  return (
                    <label key={k}>
                      {label}
                      <select value={String(v)} onChange={(e) => update(e.target.value)}>
                        {Object.entries(option).map(([key, title]) => (
                          <option value={key} key={key}>
                            {title}
                          </option>
                        ))}
                      </select>
                    </label>
                  )
                if (typeof def === 'number')
                  return (
                    <label key={k}>
                      <span className="row">
                        {label}
                        {max <= 64 && <b>{v}</b>}
                      </span>
                      <input
                        type={max <= 64 ? 'range' : 'number'}
                        value={Number(v)}
                        min={option}
                        max={max}
                        onChange={(e) => update(+e.target.value)}
                      />
                    </label>
                  )
                return (
                  <label key={k}>
                    {label}
                    <input value={String(v)} maxLength={option} onChange={(e) => update(e.target.value)} />
                  </label>
                )
              })}
            </div>
          </>
        )}
      </div>
      <div className="footer">
        <small>
          {warning ||
            (space.billing
              ? (charge ? 'Создание ' + money(charge) + ' · ' : '') + money(rate(c)) + '/ч'
              : guest
                ? 'Демо сохраняется в этом браузере'
                : 'Автостоп через 10 минут без игроков')}
        </small>
        <button className="primary" disabled={busy || !fits} onClick={save}>
          {busy ? 'Сохраняем…' : server ? 'Сохранить' : 'Создать ядро'}
        </button>
      </div>
    </>
  )
}
