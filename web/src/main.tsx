import { lazy, Suspense, useEffect, useRef, useState, type FormEvent } from 'react'
import { createRoot } from 'react-dom/client'
import {
  Box,
  LayoutDashboard,
  Grid2x2Plus,
  Users,
  Network,
  Wallet,
  Plus,
  X,
  ChevronDown,
  Copy,
  LogOut,
  SlidersHorizontal,
  Trash2,
  Puzzle,
  Check,
  Power,
  ArrowLeft,
  LogIn,
} from 'lucide-react'
import '@fontsource-variable/tiktok-sans'
import './style.css'
import { Desktop, Face, initial, widgets, Status } from './Desktop'
import {
  api,
  money,
  rate,
  ramLabel,
  local,
  type Config,
  type Layout,
  type Server,
  type Space,
  type User,
} from './model'

const Fleet = lazy(() => import('./Fleet'))
const Editor = lazy(() => import('./Editor'))

function App() {
  const [serversPage, page] = useState(location.hash === '#servers')
  useEffect(() => {
    function navigate() {
      page(location.hash === '#servers')
      open()
      window.scrollTo(0, 0)
    }
    window.addEventListener('hashchange', navigate)
    return () => window.removeEventListener('hashchange', navigate)
  }, [])
  const [space, set] = useState<Space>(local),
    [setup, first] = useState(false),
    [offline, down] = useState(false)
  const [loaded, ready] = useState(false)
  const [panel, show] = useState(''),
    [id, choose] = useState<number>(),
    [editUser, select] = useState<User>()
  const [error, warn] = useState(''),
    [busy, wait] = useState(false),
    [toast, tell] = useState('')
  const dialog = useRef<HTMLDialogElement>(null),
    rev = useRef(0),
    queue = useRef(Promise.resolve())
  const guest = !space.me,
    me = space.users.find((u) => u.id === space.me)!,
    owner = space.users.find((u) => u.id === space.owner)!
  const server = space.servers.find((s) => s.id === id)
  const addr =
    (server?.direct && !server.stats.transfer
      ? server.direct
      : location.hostname === 'localhost'
        ? '127.0.0.1'
        : location.hostname) +
    ':' +
    server?.port
  const active = server && ['starting', 'on'].includes(server.stats.state)
  function open(p = '', s?: Server, u?: User) {
    if (p === 'Игровые узлы' || p === 'Серверы') {
      location.hash = 'servers'
      p = ''
    }
    warn('')
    show(p)
    choose(s?.id)
    select(u)
  }
  function menu(s: Server) {
    open('Управление', s)
  }
  function power(s: Server) {
    open(['on', 'starting'].includes(s.stats.state) ? 'Остановить ядро' : 'Запустить ядро', s)
  }
  function edit(s: Server, mods = false) {
    if (['on', 'starting'].includes(s.stats.state) && !guest) {
      menu(s)
      return
    }
    open(mods ? 'Настроить моды' : 'Настройки ядра', s)
  }
  async function refresh(uid?: number) {
    const n = ++rev.current
    const data = await api<Space & { setup?: boolean }>('workspace' + (uid ? '?owner=' + uid : ''))
    if (n !== rev.current) return
    down(false)
    first(!!data.setup)
    set(data.me ? data : local())
  }
  useEffect(() => {
    refresh().catch(() => down(true)).finally(() => ready(true))
  }, [])
  useEffect(() => {
    if (!loaded) return
    let pending = false
    const load = async () => {
      if (document.hidden || pending) return
      pending = true
      try {
        await refresh(space.owner || undefined)
      } catch {
        down(true)
      } finally {
        pending = false
      }
    }
    const timer = setInterval(load, serversPage && me.admin ? 4000 : 12000)
    document.addEventListener('visibilitychange', load)
    return () => {
      clearInterval(timer)
      document.removeEventListener('visibilitychange', load)
    }
  }, [loaded, space.owner, serversPage, me.admin])
  useEffect(() => {
    if (panel) {
      dialog.current?.showModal()
      dialog.current?.querySelector('.scroll')?.scrollTo(0, 0)
    } else dialog.current?.close()
  }, [panel])
  useEffect(() => {
    if (toast) {
      const t = setTimeout(() => tell(''), 3000)
      return () => clearTimeout(t)
    }
  }, [toast])
  function demo(next: Space) {
    localStorage.setItem('hosted-demo', JSON.stringify(next))
    set(next)
  }
  function layout(value: Layout) {
    const next = { ...space, layout: value }
    if (guest) {
      demo(next)
      return
    }
    ++rev.current
    set(next)
    queue.current = queue.current
      .then(async () => {
        await api('layout/' + space.owner, value)
      })
      .catch(() => tell('Не удалось сохранить раскладку'))
  }
  async function run(task: () => Promise<unknown>, uid = space.owner) {
    if (busy) return
    wait(true)
    warn('')
    try {
      await task()
      if (!guest || panel === 'Войти' || panel === 'Регистрация') await refresh(uid)
      open()
    } catch (e) {
      warn((e as Error).message)
    } finally {
      wait(false)
    }
  }
  async function save(config: Config, file?: File) {
    await run(async () => {
      if (guest) {
        const key = id ?? Math.max(0, ...space.servers.map((s) => s.id)) + 1
        let port = server?.port ?? 25565
        while (!server && space.servers.some((s) => s.port === port)) port++
        const s: Server = { ...config, id: key, port, stats: server?.stats || { state: 'off' } }
        demo({
          ...space,
          servers: id ? space.servers.map((x) => (x.id === id ? s : x)) : [...space.servers, s],
        })
      } else {
        const result = await api<{ id: number }>('servers', { id, owner: space.owner, config })
        if (file) {
          try {
            await api('upload/' + result.id + '?title=' + encodeURIComponent(file.name), file)
          } catch (e) {
            await refresh(space.owner)
            choose(result.id)
            throw new Error('Ядро сохранено, JAR не добавлен. ' + (e as Error).message)
          }
        }
      }
      tell(guest ? 'Демо сохранено в браузере' : 'Сборка сохранена')
    })
  }
  function control(action: string) {
    run(async () => {
      if (!guest) {
        await api('servers/' + id + '/' + action, { eula: action === 'start' })
        return
      }
      const servers = space.servers
        .filter((s) => action !== 'delete' || s.id !== id)
        .map((s): Server =>
          s.id !== id
            ? s
            : {
                ...s,
                stats:
                  action === 'start' ? { state: 'on', players: 0, cpu: 10, memory: 820 } : { state: 'off' },
              },
        )
      demo({ ...space, servers })
      tell('Изменения только в деморежиме')
    })
  }
  function form(e: FormEvent<HTMLFormElement>) {
    e.preventDefault()
    const data = Object.fromEntries(new FormData(e.currentTarget))
    if (panel === 'Регистрация') run(() => api('auth/register', data), 0)
    else if (panel === 'Войти') run(() => api('auth/' + (setup ? 'setup' : 'login'), data), 0)
    else run(() => api('users', { ...data, id: editUser?.id, admin: !!data.admin, blocked: !!data.blocked }))
  }
  const isEditor = ['Создать ядро', 'Настройки ядра', 'Настроить моды'].includes(panel)
  const list = space.layout.widgets || initial
  const nav = [
    { name: 'Рабочий стол', icon: LayoutDashboard },
    { name: 'Ядра', icon: Box },
    { name: 'Моды', icon: Puzzle },
    ...(me.admin
      ? [
          { name: 'Пользователи', icon: Users },
          { name: 'Серверы', icon: Network },
        ]
      : []),
  ]
  const add = () => open('Создать ядро')
  if (!loaded) return <main aria-busy="true">Открываем пространство…</main>
  return (
    <>
      <header>
        <div className="bar">
          <button
            className="brand"
            onClick={() => {
              open()
              location.hash = ''
              window.scrollTo(0, 0)
            }}
          >
            <img src="/cube.svg" alt="" />
            hosteD
          </button>
          <nav>
            {nav.map(({ name, icon: Icon }, i) => (
              <button
                key={name}
                aria-label={name}
                onClick={() => {
                  if (!i) location.hash = ''
                  open(i ? name : '')
                }}
                className={
                  (!panel && (serversPage && me.admin ? name === 'Серверы' : !i)) || panel === name
                    ? 'current'
                    : ''
                }
              >
                <Icon />
                {name}
              </button>
            ))}
          </nav>
          <div className="account">
            {guest ? (
              <>
                <span className="demo">Демо</span>
                <button onClick={() => open('Войти')} className="signin">
                  <LogIn />
                  Войти
                </button>
              </>
            ) : (
              <>
                {space.billing && (
                  <button className="wallet" onClick={() => open('Баланс')}>
                    <Wallet />
                    {money(me.balance)}
                  </button>
                )}
                <button onClick={() => open('Профиль')}>
                  <Face i={me.id % 8} />
                  <span>{me.login}</span>
                  <ChevronDown size={16} />
                </button>
              </>
            )}
          </div>
        </div>
      </header>
      {serversPage && me.admin ? (
        <Suspense fallback={<main aria-busy="true">Загружаем серверы…</main>}>
          <Fleet
            space={space}
            offline={offline}
            refresh={() => refresh(space.owner)}
            connect={() => open('Подключить узел')}
          />
        </Suspense>
      ) : (
        <main>
          <div className="tools">
            <h1>
              {space.me === space.owner ? (
                'Моё пространство'
              ) : (
                <button onClick={() => run(async () => {}, space.me)}>
                  <ArrowLeft />
                  {owner.login}
                </button>
              )}
            </h1>
            <div>
              <button onClick={() => open('Виджеты')}>
                <Grid2x2Plus />
                Виджеты
              </button>
              <button className="primary" onClick={add}>
                <Plus />
                Создать ядро
              </button>
            </div>
          </div>
          {offline && !guest && <p role="alert">Нет связи с панелью. Показаны последние данные.</p>}
          {space.disk && (
            <p role={space.disk.warning || space.disk.error ? 'alert' : undefined}>
              {space.disk.error || (
                <>
                  Хранилище · {(space.disk.used / 1e9).toLocaleString('ru', { maximumFractionDigits: 2 })} / 5 ГБ
                  {space.disk.warning && ' · Место заканчивается. Освободите место для сохранений.'}
                </>
              )}
            </p>
          )}
          <Desktop
            key={space.owner}
            space={space}
            add={add}
            save={layout}
            power={power}
            menu={menu}
            open={(s) => edit(s)}
          />
        </main>
      )}
      <dialog
        ref={dialog}
        aria-labelledby="modalTitle"
        className={isEditor ? 'wide' : ''}
        onCancel={(e) => {
          e.preventDefault()
          if (!busy) open()
        }}
        onClick={(e) => {
          if (e.target === dialog.current && !busy) open()
        }}
      >
        <div className="modal">
          <div className="heading">
            <h2 id="modalTitle">
              {panel === 'Войти' && setup
                ? 'Создать администратора'
                : panel === 'Управление'
                  ? server?.name
                  : panel}
            </h2>
            <button className="quiet" title="Закрыть" disabled={busy} onClick={() => open()}>
              <X />
            </button>
          </div>
          {error && <div role="alert">{error}</div>}
          {isEditor ? (
            <Suspense fallback={<div className="scroll" aria-busy="true">Открываем настройки…</div>}>
              <Editor
                space={space}
                server={server}
                busy={busy}
                admin={me.admin}
                guest={guest}
                curse={space.curse}
                mods={panel === 'Настроить моды'}
                submit={save}
              />
            </Suspense>
          ) : (
            <div className="scroll">
              {panel === 'Виджеты' && (
                <>
                  <p>Выберите, что показывать на рабочем столе.</p>
                  {Object.entries(widgets).map(([key, title]) => (
                    <button
                      key={key}
                      className="line"
                      aria-pressed={list.includes(key)}
                      onClick={() =>
                        layout({
                          ...space.layout,
                          widgets: list.includes(key) ? list.filter((x) => x !== key) : [...list, key],
                        })
                      }
                    >
                      {title}
                      {list.includes(key) ? <Check /> : <Plus />}
                    </button>
                  ))}
                </>
              )}
              {['Ядра', 'Моды'].includes(panel) && (
                <>
                  {panel === 'Моды' && (
                    <p>Выберите сборку для установки модов. Для смены загрузчика откройте настройки ядра.</p>
                  )}
                  {space.servers.map((s) => (
                    <button
                      className="entry line"
                      key={s.id}
                      onClick={() => (panel === 'Ядра' ? menu(s) : edit(s, true))}
                    >
                      <i className={'thumb art' + s.cover} />
                      <div>
                        <b>{s.name}</b>
                        <small>
                          {s.loader} {s.version}
                        </small>
                      </div>
                      {panel === 'Ядра' ? <Status s={s} /> : <span>Моды ({s.mods.length})</span>}
                    </button>
                  ))}
                  <button className="primary full" onClick={add}>
                    <Plus />
                    Создать ядро
                  </button>
                </>
              )}
              {panel === 'Управление' && server && (
                <>
                  <div className={'preview art' + server.cover}>
                    <Status s={server} />
                  </div>
                  <div className="entry">
                    <b>
                      {server.loader} {server.version}
                    </b>
                    <small>
                      {server.cpu} CPU / {ramLabel(server.ram)}
                    </small>
                  </div>
                  {server.direct && server.stats.transfer && (
                    <small>
                      Прямой адрес {server.direct}:{server.port}
                    </small>
                  )}
                  {!guest && (
                    <button
                      className="line"
                      onClick={async () => {
                        try {
                          await navigator.clipboard.writeText(addr)
                          tell('Скопировано')
                          open()
                        } catch {
                          warn('Скопируйте адрес вручную: ' + addr)
                        }
                      }}
                    >
                      {addr}
                      <Copy />
                    </button>
                  )}
                  <button className="line" onClick={() => power(server)}>
                    <Power />
                    {active ? 'Остановить' : 'Запустить'}
                  </button>
                  {server.stats.state === 'error' && (
                    <p>Ядро остановилось с ошибкой. Попросите администратора проверить журнал запуска.</p>
                  )}
                  {active && !guest && (
                    <p>
                      Остановите сервер перед изменением настроек или модов. Пустой сервер выключится через 10
                      минут.
                    </p>
                  )}
                  <button className="line" disabled={active && !guest} onClick={() => edit(server)}>
                    <SlidersHorizontal />
                    Настройки ядра
                  </button>
                  <button className="line" disabled={active && !guest} onClick={() => edit(server, true)}>
                    <Puzzle />
                    Моды ({server.mods.length})
                  </button>
                  <button className="line danger" onClick={() => open('Удалить ядро', server)}>
                    <Trash2 />
                    Удалить ядро
                  </button>
                </>
              )}
              {server && ['Запустить ядро', 'Остановить ядро', 'Удалить ядро'].includes(panel) && (
                <form
                  onSubmit={(e) => {
                    e.preventDefault()
                    control(
                      panel === 'Запустить ядро' ? 'start' : panel === 'Остановить ядро' ? 'stop' : 'delete',
                    )
                  }}
                >
                  <h3>{server.name}</h3>
                  {panel === 'Запустить ядро' && space.billing && (
                    <p>
                      {money(rate(server))}/ч · Баланс {owner.login} {money(owner.balance)}. Время считается с
                      запуска ядра. Повторной платы за создание нет.
                    </p>
                  )}
                  {guest ? (
                    <p>Деморежим меняет только данные в браузере.</p>
                  ) : panel === 'Запустить ядро' ? (
                    <>
                      <p>
                        Первый запуск может занять несколько минут. Если на сервере 10 минут нет игроков, он
                        выключится.
                      </p>
                      <label className="agree">
                        <input required type="checkbox" />Я принимаю{' '}
                        <a href="https://aka.ms/MinecraftEULA" target="_blank" rel="noreferrer">
                          EULA Minecraft
                        </a>
                      </label>
                    </>
                  ) : (
                    <p>
                      {panel === 'Удалить ядро'
                        ? 'Ядро остановится. Все его миры и настройки будут удалены без возможности восстановления.'
                        : 'Игроки отключатся. Мир сохранится.'}
                    </p>
                  )}
                  <button disabled={busy} className="primary full">
                    {busy ? 'Подождите…' : panel}
                  </button>
                </form>
              )}
              {panel === 'Баланс' && (
                <>
                  <div className="credit">
                    <small>Доступно</small>
                    <strong>{money(me.balance)}</strong>
                    <span>1 LARP = $1 · виртуальная валюта</span>
                  </div>
                  {!space.billing ? (
                    <p>Владелец панели отключил оплату. Ядра работают бесплатно.</p>
                  ) : !space.bank ? (
                    <p>Магазин LarpBank пока не подключён.</p>
                  ) : space.pending ? (
                    <>
                      <h3>Пополнение на {money(space.pending.cents)}</h3>
                      {space.pending.url ? (
                        <a
                          className="checkout"
                          href={space.pending.url}
                          referrerPolicy="no-referrer"
                          target="_blank"
                          rel="noreferrer"
                        >
                          Оплатить в LarpBank
                        </a>
                      ) : (
                        <p>Проверяем заказ в банке…</p>
                      )}
                      <p>
                        Подтвердите оплату в банке. Баланс обновится автоматически. Заказ действует 30 минут.
                      </p>
                      <p>
                        <a href="https://larpbank.185-240-121-158.sslip.io/download/LarpBank.apk">
                          Установить LarpBank
                        </a>{' '}
                        или в приложении выберите «Переводы → Оплатить по коду».
                      </p>
                    </>
                  ) : (
                    <form
                      onSubmit={async (e) => {
                        e.preventDefault()
                        const cents = Math.round(Number(new FormData(e.currentTarget).get('amount')) * 100)
                        wait(true)
                        warn('')
                        try {
                          await api('deposit', { cents })
                          await refresh(space.owner)
                        } catch (err) {
                          warn((err as Error).message)
                        } finally {
                          wait(false)
                        }
                      }}
                    >
                      <label>
                        Сумма в LARP
                        <input
                          name="amount"
                          type="number"
                          step="0.01"
                          min="0.01"
                          max="9999999.99"
                          defaultValue="25"
                          required
                        />
                      </label>
                      <button className="primary full" disabled={busy}>
                        Создать счёт
                      </button>
                    </form>
                  )}
                  <h3>Стоимость создания</h3>
                  {['Лёгкое', 'Модовое', 'Рекомендуемое'].map((title, i) => (
                    <div className="entry" key={title}>
                      {title}
                      <b>{money([1000, 2500, 700][i])}</b>
                    </div>
                  ))}
                  <p>
                    Работа стоит до $30,00 в час. Тариф зависит от выбранных CPU и памяти. При нулевом балансе
                    ядра остановятся.
                  </p>
                </>
              )}
              {panel === 'Подключить узел' && me.admin && (
                <>
                  <form
                    onSubmit={(e) => {
                      e.preventDefault()
                      const data = Object.fromEntries(new FormData(e.currentTarget))
                      run(() => api('nodes', { ...data, enabled: true }))
                    }}
                  >
                    <label>
                      HTTPS-адрес
                      <input name="url" type="url" placeholder="https://hosted1.example.org" required />
                    </label>
                    <label>
                      Ключ узла
                      <input name="key" type="password" autoComplete="off" minLength={32} required />
                    </label>
                    <button className="primary full" disabled={busy}>
                      Проверить и подключить
                    </button>
                  </form>
                </>
              )}
              {panel === 'Профиль' && (
                <>
                  <h3>{me.login}</h3>
                  {me.admin && (
                    <button className="line" onClick={() => open('Игровые узлы')}>
                      <Network />
                      Игровые узлы
                    </button>
                  )}
                  <button className="line" onClick={() => open('Баланс')}>
                    <Wallet />
                    Баланс <span>{money(me.balance)}</span>
                  </button>
                  <p>{me.admin ? 'Системный администратор' : 'Пользователь'}</p>
                  <button
                    className="line"
                    onClick={() => run(() => api('auth/logout', { login: '', password: '' }), 0)}
                  >
                    <LogOut />
                    Выйти
                  </button>
                </>
              )}
              {panel === 'Пользователи' && (
                <>
                  <button className="line" onClick={() => open('Игровые узлы')}>
                    <Network />
                    Игровые узлы
                  </button>
                  {space.users.map((u) => (
                    <div key={u.id} className="entry">
                      <button className="identity" disabled={busy} onClick={() => run(async () => {}, u.id)}>
                        <Face i={u.id % 8} />
                        <div>
                          {u.login}
                          <small>
                            {u.blocked ? 'Заблокирован' : u.admin ? 'Администратор' : 'Пользователь'}, ядер{' '}
                            {u.count}
                          </small>
                        </div>
                      </button>
                      {u.id !== me.id && (
                        <button
                          title={'Настройки ' + u.login}
                          onClick={() => open('Учётная запись', undefined, u)}
                        >
                          <SlidersHorizontal />
                        </button>
                      )}
                    </div>
                  ))}
                  <button onClick={() => open('Новый пользователь')} className="primary full">
                    <Plus />
                    Добавить пользователя
                  </button>
                </>
              )}
              {['Войти', 'Регистрация', 'Новый пользователь', 'Учётная запись'].includes(panel) && (
                <form onSubmit={form}>
                  {panel === 'Войти' && (
                    <p>
                      {offline
                        ? 'Нет связи с панелью. Повторите попытку.'
                        : setup
                          ? 'Это первый вход в hosteD. Создайте учётную запись для управления сервером.'
                          : 'Войдите или создайте аккаунт. Демо останется в этом браузере.'}
                    </p>
                  )}
                  <label>
                    Логин
                    <input
                      required
                      name="login"
                      autoComplete="username"
                      defaultValue={editUser?.login}
                      readOnly={!!editUser}
                      pattern="[a-zA-Z0-9._\-]{3,32}"
                      title="Латинские буквы, цифры, точка, дефис или подчёркивание"
                    />
                  </label>
                  <label>
                    {editUser ? 'Новый пароль (необязательно)' : 'Пароль'}
                    <input
                      type="password"
                      autoComplete={setup || panel !== 'Войти' ? 'new-password' : 'current-password'}
                      name="password"
                      required={!editUser}
                      minLength={10}
                      placeholder="От 10 символов"
                    />
                  </label>
                  {panel !== 'Войти' && panel !== 'Регистрация' && (
                    <>
                      <label className="toggle">
                        Администратор
                        <input type="checkbox" name="admin" defaultChecked={editUser?.admin} />
                      </label>
                      <label className="toggle">
                        Заблокировать вход
                        <input type="checkbox" name="blocked" defaultChecked={editUser?.blocked} />
                      </label>
                    </>
                  )}
                  <button className="primary full" disabled={busy}>
                    {panel === 'Регистрация'
                      ? 'Зарегистрироваться'
                      : panel === 'Войти'
                        ? setup
                          ? 'Создать и войти'
                          : 'Войти'
                        : 'Сохранить'}
                  </button>
                  {!setup && ['Войти', 'Регистрация'].includes(panel) && (
                    <button
                      className="full"
                      type="button"
                      onClick={() => open(panel === 'Войти' ? 'Регистрация' : 'Войти')}
                    >
                      {panel === 'Войти' ? 'Создать аккаунт' : 'Уже есть аккаунт'}
                    </button>
                  )}
                </form>
              )}
            </div>
          )}
        </div>
      </dialog>
      {toast && <div role="status">{toast}</div>}
    </>
  )
}
createRoot(document.getElementById('root')!).render(<App />)
