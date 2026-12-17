# Обзор устройств: вкладка со всеми агентами и нагрузкой устройств,
# активностью за последние два часа и поиском по дереву устройств в боковой
# панели. Имена устройств, хостов и агентов показываются как есть.

devices-overview-title = Обзор устройств
devices-overview-summary = { $devices ->
        [one] { $devices } устройство
       *[other] устройств: { $devices }
    } · { $agents ->
        [one] { $agents } агент
       *[other] агентов: { $agents }
    }
devices-overview-add-device = Добавить устройство
devices-overview-search = Поиск устройств, агентов, рабочих пространств
devices-overview-tree-search = Поиск устройств и агентов
devices-overview-no-workspace = Сначала откройте рабочее пространство
devices-overview-too-many-tabs = Открыто слишком много вкладок

# Итоги по всем устройствам.
devices-overview-working = Работают
devices-overview-working-of = из агентов: { $total }
devices-overview-blocked = Заблокированы
devices-overview-waiting = ждут вас
devices-overview-idle-or-done = Простаивают или готовы
devices-overview-ready = готовы к работе
devices-overview-online = Устройства онлайн
devices-overview-all-reachable = все доступны
devices-overview-not-connected = не подключено: { $count }

# Легенда состояний агентов.
devices-overview-legend-working = Работает
devices-overview-legend-blocked = Заблокирован
devices-overview-legend-done = Готово
devices-overview-legend-idle = Простаивает

# График активности.
devices-overview-activity = Активность агентов
devices-overview-last-hours = за последние 2 ч
devices-overview-working-now = работают сейчас
devices-overview-peak = пик { $peak } за 2 ч
devices-overview-hide-devices = Скрыть устройства
devices-overview-view-devices = Все устройства
devices-overview-axis-two-hours = 2 ч назад
devices-overview-axis-hour = 1 ч назад
devices-overview-axis-now = сейчас
# Дорожка устройства: работающие сейчас агенты из всех его агентов.
devices-overview-lane-now = { $working }/{ $total } сейчас
devices-overview-lane-connecting = подключение
devices-overview-lane-offline = оффлайн
devices-overview-lane-disabled = отключено

# Таблица устройств.
devices-overview-devices = Устройства
devices-overview-column-device = Устройство
devices-overview-column-agents = Агенты
devices-overview-column-cpu = CPU
devices-overview-column-memory = Память
devices-overview-column-gpu = GPU
devices-overview-column-vram = VRAM
devices-overview-column-disk = Свободно на диске
devices-overview-column-uptime = Время работы
devices-overview-offline = Оффлайн
devices-overview-connecting = Подключение
devices-overview-disabled = Отключено
devices-overview-no-agents = Нет агентов
devices-overview-agents-working = работают { $working }/{ $total }
devices-overview-agents-blocked = заблокировано: { $count }
devices-overview-no-match = Ни одно устройство, агент или рабочее пространство не соответствует поиску.
devices-overview-device-no-agents = На этом устройстве нет агентов.
devices-overview-device-unknown = Не подключено, поэтому его агенты неизвестны.
# Как достигается устройство, под его именем: $name — имя сессии Herdr,
# $target — SSH-назначение, $distro — WSL-дистрибутив.
devices-overview-this-machine = эта машина
devices-overview-session = сессия { $name }
devices-overview-ssh = ssh { $target }
devices-overview-wsl = WSL · { $distro }
# Вымышленный хост демо Sheprd: $host — его имя.
devices-overview-demo = демо · { $host }

# Выбор того, как показывать устройства, и карта хостов: этот компьютер,
# каждый способ добраться до других устройств и сами устройства.
devices-overview-view-table = Таблица
devices-overview-view-map = Карта
devices-overview-map-this = Этот компьютер
devices-overview-map-route-local = Локальные сессии
devices-overview-map-route-ssh = SSH
devices-overview-map-route-relay = Релеи
devices-overview-map-route-wsl = WSL
devices-overview-map-route-cloud = Облако
devices-overview-map-route-count = { $count ->
    [one] { $count } устройство
    [few] { $count } устройства
   *[other] { $count } устройств
}
devices-overview-map-too-big = Слишком много устройств, чтобы нарисовать карту.
