# Настройки > Боковая панель: что показывает страница помимо строк, которые
# находит поиск (их заголовки в settings.ftl). Имена хостов — данные.

settings-sidebar-section-layout = Макет
settings-sidebar-section-spacing = Интервалы
settings-sidebar-activity-bar-title = Показывать панель активности
settings-sidebar-activity-bar-hint = Колонка значков у левого края окна, которая переключает рабочие пространства, обзор, pull request'ы, задачи, безопасность, автоматизации, порты, использование, трассировки и память.
settings-sidebar-automations-title = Показывать автоматизации
settings-sidebar-ports-count-title = Показывать число серверов на «Порты»
settings-sidebar-ports-count-hint = Число серверов, запущенных на этом компьютере, на значке «Порты» панели активности. Если включено, Sheprd перечисляет порты этого компьютера каждые 30 секунд, пока раздел «Порты» закрыт.
settings-sidebar-merge-hosts-title = Объединять все хосты
settings-sidebar-merge-hosts-hint = Группирует рабочие пространства по уникальному проекту на всех видимых хостах и бэкендах (Herdr 1, Herdr 2, tmux). Если выключено, у каждого хоста остаётся свой раздел.
settings-sidebar-auto-workspace-groups-title = Группировать папки автоматически
settings-sidebar-auto-workspace-groups-hint = Открытая папка становится заголовком сворачиваемой группы, когда внутри неё открыты два проекта Git или два проекта, имена которых начинаются с её имени и подчёркивания. Если выключено, проекты группируют только папки, перечисленные в [sidebar] workspace_groups.
settings-sidebar-automations-hint = Раздел «Автоматизации» на панели активности. Если выключено, Sheprd не читает и не запускает демон автоматизаций ни одного хоста.
settings-sidebar-agents-header-hint = Строка заголовка «Агенты» с переключателем сортировки. Если скрыта, порядок следует ui.agent_panel_sort в Herdr, если только плагин не задаёт представление агентов — тогда строка остаётся.

## Варианты.

settings-sidebar-select-row = Строка
settings-sidebar-select-group = Группа хоста
settings-sidebar-select-group-dim = Группа, затемнить остальные
settings-sidebar-footer-always = Всегда
settings-sidebar-footer-auto = Авто
settings-sidebar-footer-never = Никогда
settings-sidebar-counts-pull-request = Pull request
settings-sidebar-counts-local = Незакоммиченные
settings-sidebar-placement-panel = Отдельный раздел
settings-sidebar-placement-nested = Под рабочими пространствами
settings-sidebar-agent-tab-names = Показывать имена вкладок в «Рабочие пространства»
settings-sidebar-agent-tab-names-description = Показывать имя каждой вкладки рядом с её агентом, когда агенты перечислены под рабочими пространствами.

## Цвета хостов.

settings-sidebar-hosts-empty = Подключитесь к хосту, чтобы задать ему цвет.
settings-sidebar-host-tint = Окрашивает заголовок хоста, его рабочие пространства, рабочие деревья и агентов.
settings-sidebar-host-uncoloured = Подключён, цвет не задан.
settings-sidebar-host-offline = Не подключён.
# Поле hex для хоста без цвета.
