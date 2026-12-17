# Настройки > Общие, кроме строк, которые находит поиск (settings.ftl).

## Группы на странице.

settings-general-section-interface = Интерфейс
settings-general-section-features = Возможности
settings-general-section-clipboard = Буфер обмена
settings-general-section-worktrees = Рабочие деревья
settings-general-section-browser-skill = Навык браузера
settings-general-section-startup = Запуск
settings-general-section-updates = Обновления

## Строки.

# Первый вариант выбора языка. $language — название языка (на самом этом языке),
# который выбирают системные настройки (English, עברית).
settings-general-language-system = Системный ({ $language })
# Тег языка из настройки `language`, для которого нет сообщений. $tag — тег BCP 47
# (fr-CA); $language — название языка, на котором показывается интерфейс вместо него.
settings-general-language-unavailable = { $tag }, показывается на { $language }

settings-general-menu-bar = Показывать строку меню
settings-general-menu-bar-description = Строка меню в верхней части окна. Пока она скрыта, F10 открывает меню поверх окна, а «Переключить строку меню» возвращает её.
settings-general-window-controls = Показывать кнопки окна
settings-general-window-controls-description = Рисовать кнопки свернуть, развернуть и закрыть в строке меню, а когда строка меню скрыта — в строке заголовка. Отключите серверные декорации в оконном менеджере, чтобы не было двойной панели.
settings-general-browser-skill-missing = Не установлен.
settings-general-browser-skill-install = Установить
settings-general-browser-skill-remove = Удалить
# Собственный переключатель автозапуска Windows выключил запись.
settings-general-launch-at-login-disabled = Выключено в «Настройки > Приложения > Автозагрузка». Включите обратно там.
settings-general-error-launch-at-login = Запуск при входе: { $error }
