# Plan credit along the composer's foot. $amount is a share of the plan's
# five-hour window, such as 0.8%, or while the plan is not yet measured an
# API price, such as $0.42.
chat-credit-per-prompt = { $amount }/запрос
chat-credit-chat = { $amount } этот чат
chat-credit-hour = { $amount } за последний час
# The line's tooltip, one sentence per line. $model is a model's id, such
# as claude-opus-5-5; $dollars is an API price; $spans counts the stretches
# between two plan reads that measured it.
chat-credit-hint-prompt = Около { $amount } за запрос с { $model }
chat-credit-hint-chat = Этот чат использовал { $amount } ({ $dollars } по ценам API)
chat-credit-hint-hour = За последний час использовано { $amount }
chat-credit-hint-measured = Измерено по 5-часовому окну вашего тарифа за { $spans } промежутков между чтениями.
chat-credit-hint-partly = Среднее по тарифу измерено за { $spans } промежутков; эта модель и уровень мышления пока оценочные.
chat-credit-hint-estimated = Оценено по ценам API, пока Sheprd не прочитает использование вашего тарифа достаточное число раз.
# Above the composer: a model suggested for the draft. $model is the
# model's name, such as Sonnet; $factor how much credit it uses against
# the current one, such as 0.3× or ~2.1× while estimated.
chat-credit-suggest-light = Лёгкая задача: { $model } скорее всего справится, при { $factor } кредита.
chat-credit-suggest-deep = Глубокая работа: { $model } может справиться лучше, при { $factor } кредита.
chat-credit-suggest-use = Использовать { $model }

