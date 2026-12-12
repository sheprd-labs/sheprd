# The header over the turns a conversation brought when it was continued in
# this chat, such as a terminal agent's. It opens and folds them.
chat-earlier-show = { $count ->
    [one] Показать { $count } более ранний ход
   *[other] Показать { $count } более ранних ходов
}
chat-earlier-hide = { $count ->
    [one] Скрыть { $count } более ранний ход
   *[other] Скрыть { $count } более ранних ходов
}

