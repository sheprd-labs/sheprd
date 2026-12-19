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
    [one] Вас не было { $hours } час.
    [few] Вас не было { $hours } часа.
   *[other] Вас не было { $hours } ч.
} { $count ->
    [one] Есть { $count } вещь, на которую стоит взглянуть.
    [few] Есть { $count } вещи, на которые стоит взглянуть.
   *[other] Есть { $count } вещей, на которые стоит взглянуть.
}
suggestions-welcome-waiting = { $count ->
    [one] Ждёт одно предложение.
   [few] Ждут предложения: { $count }.
   *[other] Предложений ждёт: { $count }.
}
suggestions-welcome-more = { $count ->
    [one] Ещё { $count } ждёт в строке состояния.
    [few] Ещё { $count } ждут в строке состояния.
   *[other] Ещё { $count } ждут в строке состояния.
}
suggestions-welcome-kept = Если закрыть, они останутся в строке состояния.
suggestions-welcome-kept-hidden = Если закрыть, они появятся в следующий раз, когда вы вернётесь.
suggestions-not-now = Не сейчас
suggestions-chip = { $count ->
    [one] Одно предложение
   [few] Предложения: { $count }
   *[other] Предложений: { $count }
}
suggestions-list-title = Предложения
