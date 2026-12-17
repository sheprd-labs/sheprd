# Предложения: что приложение предлагает сделать дальше вне какого-либо запроса.

suggestions-away-title = Спросить агента, что требует вашего внимания дальше
suggestions-away-reason = { $hours ->
    [one] Вас не было час
   *[other] Вас не было { $hours } ч
}
suggestions-away-prompt = Расскажи, что мне нужно сделать дальше, посмотрев на все pull request'ы, над которыми я работал за последний день, и на то, что их блокирует.
suggestions-usage-title = Посмотреть использование
suggestions-usage-reason = Сегодняшние токены в { $times }× больше обычного дня
suggestions-start-agent = Запустить { $agent }
suggestions-start = Запустить агента
suggestions-open = Открыть { $panel }
suggestions-later = Позже
suggestions-later-hint = Скрыть на 4 часа
suggestions-dismiss = Скрыть
suggestions-dismiss-hint = Скрыть; сегодня это больше не будет предлагаться
suggestions-prompt-quote = «{ $prompt }»
suggestions-starting = Запуск { $agent }…
suggestions-no-agent = На этом устройстве нет агента, который может начать чат
suggestions-panel-no-bar = { $panel } отображается на панели активности; включите его в «Настройки > Боковая панель» или выйдите из режима zen
suggestions-panel-hidden = { $panel } выключен; включите его в «Настройки > Боковая панель»
suggestions-welcome-title = С возвращением
suggestions-welcome-away = { $hours ->
    [one] Вас не было час.
   *[other] Вас не было { $hours } ч.
} { $count ->
    [one] Есть одна вещь, на которую стоит взглянуть.
   *[other] Вещей, на которые стоит взглянуть: { $count }.
}
suggestions-welcome-waiting = { $count ->
    [one] Ждёт одно предложение.
   *[other] Предложений ждёт: { $count }.
}
suggestions-welcome-more = { $count ->
    [one] Ещё одно ждёт в строке состояния.
   *[other] Ещё ждут в строке состояния: { $count }.
}
suggestions-welcome-kept = Если закрыть, они останутся в строке состояния.
suggestions-welcome-kept-hidden = Если закрыть, они появятся в следующий раз, когда вы вернётесь.
suggestions-not-now = Не сейчас
suggestions-chip = { $count ->
    [one] Одно предложение
   *[other] Предложений: { $count }
}
suggestions-list-title = Предложения
