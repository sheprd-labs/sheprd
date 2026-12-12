# How long ago something happened, after a label or inside a sentence:
# "Last seen 3 h ago", "Restore it from 2 days ago?". $count is whole
# minutes, hours, or days.

ago-now = только что
ago-minutes = { $count } мин. назад
ago-hours = { $count } ч. назад
ago-days = { $count ->
    [1] вчера
    [one] { $count } день назад
    [few] { $count } дня назад
    [many] { $count } дней назад
   *[other] { $count } дней назад
}
