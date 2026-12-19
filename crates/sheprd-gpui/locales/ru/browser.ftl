# Browser tabs: web pages and files an agent wrote, shown beside a
# workspace's terminals.

browser-unsupported = Вкладки браузера требуют macOS, Windows или Linux на X11
browser-no-pages = Встроенные страницы требуют macOS, Windows или Linux на X11
browser-open-workspace-first = Сначала откройте рабочее пространство
browser-too-many-tabs = Открыто слишком много вкладок браузера

# The address field above a page.
browser-address-placeholder = Введите адрес
browser-address-invalid = Адрес не http и не https

# The button that starts or stops taking notes on the page for an agent.
browser-annotate = Аннотировать

# What a tab shows where its page is not there yet. $error is why the
# system could not create the page, in its own words.
browser-page-failed = Не удалось показать эту страницу: { $error }
browser-page-empty = Введите адрес выше и нажмите Return.
browser-page-unsupported = Эта сессия не может показывать страницы в окне; откройте их в системном браузере.
browser-page-loading = Загрузка…

# Tab titles. A new tab has no address yet.
browser-tab-new = Новая вкладка
# A review of a checkout's changes. $branch is its branch.
browser-tab-review = Просмотр · { $branch }
# An orchestrator tab. $repo is a repository's name.
browser-tab-orchestrator = Оркестратор · { $repo }
browser-tab-devices = Устройства
browser-tab-demo-journal = Демо-журнал
browser-tab-terminal = Терминал
browser-tab-machine = { $name }

# Confirmation card when a local page opened in the system browser calls
# `sheprd.send(...)`. The page cannot confirm or send on its own.
# $summary is the one-line summary the page sent.
browser-loopback-result-title = Страница отправила результат: { $summary }
browser-loopback-result-title-empty = Страница отправила результат
browser-loopback-result-question = Отправить агенту?
browser-loopback-result-no-agent = Панель агента не привязана; скопируйте результат.
browser-loopback-result-send = Отправить агенту
browser-loopback-result-copy = Копировать
browser-loopback-result-dismiss = Закрыть
browser-loopback-result-sent = Результат отправлен агенту
browser-loopback-result-kept = Результат сохранён для агента
browser-loopback-result-copied = Результат скопирован
# Shown when more than one page result is waiting for confirmation.
browser-loopback-result-queued = 1 из { $count }

