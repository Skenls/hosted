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
import { api, blank, recommended, type Config, type Mod, type Server } from './model'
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
                c.version === '1.21.1' &&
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
  if (c.loader === 'Paper') return <p>Для модов выберите Fabric, Forge или NeoForge в разделе «Сборка».</p>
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
        <p>Для CurseForge администратору нужно задать CURSEFORGE_API_KEY.</p>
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
type Props = {
  server?: Server
  admin: boolean
  guest: boolean
  curse: boolean
  mods: boolean
  busy: boolean
  submit: (c: Config, file?: File) => void
}
export function Editor({ server, admin, guest, curse, mods, busy, submit }: Props) {
  const [c, set] = useState<Config>(server || blank),
    [tab, show] = useState(mods ? 'Моды' : 'Сборка')
  const [file, pick] = useState<File>(),
    [warning, warn] = useState('')
  const patch = (p: Partial<Config>) => set({ ...c, ...p })
  const preset =
    c.loader === 'Paper'
      ? 0
      : c.loader === 'Fabric' &&
          c.version === '1.21.1' &&
          recommended.every((m) => c.mods.some((x) => x.key === m.key))
        ? 2
        : 1
  const group = schema[tab as keyof typeof schema]
  function engine(p: Partial<Config>) {
    if (
      (c.mods.length || file) &&
      !window.confirm('При смене версии или загрузчика список модов будет заменён. Продолжить?')
    )
      return
    pick(undefined)
    patch({ mods: [], ...p })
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
        {['Сборка', 'Моды', ...Object.keys(schema)].map((t) => (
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
            <h3>Ядро</h3>
            <div className="presets">
              {[Box, Layers, Boxes].map((Icon, i) => (
                <button
                  className={preset === i ? 'chosen' : ''}
                  key={i}
                  onClick={() => {
                    if (i !== preset)
                      engine(
                        i === 2
                          ? { loader: 'Fabric', version: '1.21.1', mods: recommended }
                          : { loader: i ? 'Fabric' : 'Paper' },
                      )
                  }}
                >
                  <Icon />
                  {['Лёгкое', 'Модовое', 'Рекомендуемое'][i]}
                  <small>{['Paper без модов', 'Свой набор модов', 'Fabric + 3 мода'][i]}</small>
                </button>
              ))}
            </div>
            {preset === 2 && (
              <p>
                Fabric API, Lithium и FerriteCore для Minecraft 1.21.1. Список можно изменить во вкладке
                «Моды».
              </p>
            )}
            <div className="formgrid">
              <label>
                Версия Minecraft
                <select value={c.version} onChange={(e) => engine({ version: e.target.value })}>
                  {['1.21.4', '1.21.1', '1.20.4', '1.20.1']
                    .filter((v) => v !== '1.20.1' || c.loader !== 'NeoForge')
                    .map((v) => (
                      <option key={v}>{v}</option>
                    ))}
                </select>
              </label>
              <label>
                Загрузчик
                <select
                  disabled={!preset}
                  value={c.loader}
                  onChange={(e) => engine({ loader: e.target.value })}
                >
                  {(preset
                    ? ['Fabric', 'Forge', ...(c.version === '1.20.1' ? [] : ['NeoForge'])]
                    : ['Paper']
                  ).map((l) => (
                    <option key={l}>{l}</option>
                  ))}
                </select>
              </label>
              {(['ram', 'cpu'] as const).map((k) => (
                <label key={k}>
                  <span className="row">
                    {k === 'ram' ? 'Память Java' : 'Потоки CPU'}
                    <b>
                      {c[k]}
                      {k === 'ram' ? ' ГБ' : ''}
                    </b>
                  </span>
                  <input
                    type="range"
                    min="1"
                    max={k === 'ram' ? 8 : 4}
                    value={c[k]}
                    onChange={(e) => patch({ [k]: +e.target.value })}
                  />
                </label>
              ))}
            </div>
            {server && (c.loader !== server.loader || c.version !== server.version) && (
              <p>
                Другая версия или загрузчик откроет отдельный мир. Чтобы вернуться к прежнему, выберите
                прошлую комбинацию.
              </p>
            )}
            <button className="line" onClick={() => show('Мир')}>
              Настроить мир <ChevronRight />
            </button>
          </>
        ) : tab === 'Моды' ? (
          <>
            {admin && c.loader !== 'Paper' && (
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
            {tab === 'Мир' && (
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
                <p>
                  Сид и тип генерации действуют при создании нового мира. Изменение этих полей не пересоздаёт
                  существующую карту.
                </p>
              </>
            )}
            <div className="formgrid">
              {Object.entries(group).map(([k, spec]) => {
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
                      <input type="checkbox" checked={!!v} onChange={(e) => update(e.target.checked)} />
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
          {warning || (guest ? 'Демо сохраняется в этом браузере' : 'Автостоп через 10 минут без игроков')}
        </small>
        <button className="primary" disabled={busy} onClick={save}>
          {busy ? 'Сохраняем…' : server ? 'Сохранить' : 'Создать ядро'}
        </button>
      </div>
    </>
  )
}
