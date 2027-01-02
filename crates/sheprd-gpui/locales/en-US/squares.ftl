# The status bar's square per agent, the line beside them, and their list.
squares-label = Agents: { $needs } need you, { $finished } finished, { $working } working, { $idle } idle
squares-hint = { $agent } · { $host } · { $state }
squares-idle = idle
squares-working = working
squares-finished = finished
squares-needs = needs you
squares-needs-since = needs you · { $since }
squares-finished-since = finished · { $since }
squares-count-working = { $count } working
squares-count-needs = { $count ->
    [one] { $count } needs you
   *[other] { $count } need you
}
squares-count-idle = { $count } idle
# Agents the list has no room to name.
squares-more = and { $count } more
squares-said = finished: “{ $said }”
squares-asks = asks: { $question }
squares-read = Read
squares-open = Open
squares-next = Next
squares-title = Agents
squares-span = Last 2 hours
