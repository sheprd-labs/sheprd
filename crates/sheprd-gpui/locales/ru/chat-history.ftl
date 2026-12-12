# The header over the first row when older entries live in the chat's kept
# thread on disk, are loading, or were trimmed.
chat-history-load = Загрузить более ранние сообщения
# $count: the prompts sent before the first message loaded.
chat-history-load-count = { $count ->
    [one] Загрузить более ранние сообщения · { $count } более ранний запрос
   *[other] Загрузить более ранние сообщения · { $count } более ранних запросов
}
chat-history-loading = Загрузка более ранних сообщений…
chat-history-loading-count = { $count ->
    [one] Загрузка более ранних сообщений… остался { $count } запрос
   *[other] Загрузка более ранних сообщений… осталось { $count } запросов
}
chat-history-trimmed = Более ранние сообщения были обрезаны

# The timeline's marker after the first prompt, for those it leaves out.
# $count: how many prompts.
chat-history-hidden = { $count ->
    [one] { $count } запрос не показан
   *[other] { $count } запросов не показано
}
chat-history-hidden-some = Некоторые запросы не показаны
chat-history-hidden-deleted = Самые старые удалены: разговор достиг лимита размера.

