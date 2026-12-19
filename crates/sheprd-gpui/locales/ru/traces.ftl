# Трассировки: все сессии агентов на этом компьютере, с сообщениями по дням
# по агентам, фильтром и поиском, а также событиями одной сессии. Имена
# агентов, хостов, моделей и папок показываются как есть.

traces-title = Трассировки
traces-subtitle = Сессии агентов на подключённых компьютерах, сохранённые здесь для доступа офлайн
traces-search = Поиск по сессиям, папкам, веткам, моделям
traces-starting = Чтение сессий агентов…
traces-failed = Не удалось прочитать сессии агентов: { $error }
traces-none = Подходящих сессий нет. Расширьте диапазон или очистите поиск.
traces-more = { $count ->
        [one] Ещё { $count } сессия; сузьте фильтр, чтобы увидеть её
       [few] Ещё сессии: { $count }; сузьте фильтр, чтобы увидеть их
       *[other] Ещё сессий: { $count }; сузьте фильтр, чтобы увидеть их
    }
traces-untitled = Сессия без названия
traces-close = Закрыть

# Фильтры диапазона и агента.
traces-range-week = 7 дней
traces-range-month = 30 дней
traces-range-quarter = 90 дней
traces-range-year = 1 год
traces-agent-all = Все агенты
traces-agent-claude = Claude Code
traces-agent-codex = Codex
traces-agent-pi = Pi
traces-agent-omp = omp
traces-all-hosts = Все хосты
traces-labels = Метки
traces-hosts = Хосты
traces-host-disambiguated = { $host } · { $id }

# Итоги по показанным сессиям.
traces-tile-sessions = Сессии
traces-tile-hosts = { $count ->
        [one] на { $count } компьютере
        [few] на { $count } компьютерах
       *[other] на { $count } компьютерах
    }
traces-tile-messages = Сообщения
traces-tile-tools = Вызовы инструментов
traces-tile-errors = { $count ->
        [one] { $count } ошибка
        [few] { $count } ошибки
       *[other] { $count } ошибок
    }
traces-tile-tokens = Токены

# Диаграмма.
traces-chart-title = Сообщения по дням
traces-activity-loading = Чтение активности для этого выбора…
traces-activity-failed = Не удалось прочитать активность для этого выбора: { $error }
traces-chart-summary = { $messages } сообщ. за { $days } дн.

# Колонки таблицы.
traces-column-updated = Обновлено
traces-column-session = Сессия
traces-column-host = Компьютер
traces-column-model = Модель
traces-column-messages = Сообщ.
traces-column-tools = Инструменты
traces-column-tokens = Токены

# Сведения и события одной сессии.
traces-fact-agent = Агент
traces-fact-host = Компьютер
traces-fact-model = Модель
traces-fact-folder = Папка
traces-fact-branch = Ветка
traces-fact-started = Начало
traces-fact-tokens = Токены
traces-fact-tokens-value = { $input } вход · { $output } выход
traces-events-loading = Чтение событий…
traces-events-failed = Не удалось прочитать события этой сессии: { $error }
traces-events-none = Событий пока нет
traces-event-user = Вы
traces-event-agent = Агент
traces-event-thinking = Размышление
traces-event-tool = Инструмент
traces-event-result = Результат
traces-event-error = Ошибка

traces-replication-summary = { $count ->
        [0] Нет подключённых хостов для синхронизации. Ранее реплицированные сессии остаются доступными.
        [one] Двусторонний обмен трассировками с { $count } подключённым хостом, включая трассировки, полученные с других хостов.
        [few] Двусторонний обмен трассировками с { $count } подключёнными хостами, включая трассировки, полученные с других хостов.
       *[other] Двусторонний обмен трассировками с { $count } подключёнными хостами, включая трассировки, полученные с других хостов.
    }
traces-replication-waiting = Ожидание синхронизации
traces-replication-syncing = Синхронизация…
traces-replication-ready = Актуально на момент последнего обмена
traces-replication-failed = Не удалось синхронизировать: { $error }. Проверьте подключение и версию sheprd-acp на хосте.
traces-replication-peer = { $host }: { $status }

traces-overlap-title = Одновременно работающие агенты
traces-overlap-recent = Активны за последние 15 мин: { $count }
traces-overlap-peak = Пик { $count } · { $time }
traces-overlap-rule = Дневной пик. Каждая сессия учитывается в течение 15 минут после ответа, события размышления или вызова инструмента. Выберите пик, чтобы увидеть его сессии.
traces-overlap-selection = Сессии, активные в { $time }
traces-overlap-clear = Показать все сессии
traces-overlap-agent = { $count } { $agent }
