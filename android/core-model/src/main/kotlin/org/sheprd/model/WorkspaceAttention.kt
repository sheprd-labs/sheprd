package org.sheprd.model

/** Home.waiting also includes unread replies. The red pill counts only actionable rows. */
fun Home.requestCount(computer: Computer): Int {
    var count = 0
    for (workspace in workspaces) {
        count += workspace.chats.count { ChatItem(computer, workspace, it).needsYou }
        for (terminal in workspace.terminals) {
            TerminalItem(computer, workspace, terminal).forEachRequest { count++ }
        }
    }
    return count
}

private inline fun TerminalItem.forEachRequest(visit: (TerminalItem) -> Unit) {
    if (needsYou && paneId != null) visit(this)
    for (pane in terminal.panes) {
        val splitAgent = pane.agent ?: continue
        if (splitAgent.pane != pane.pane || splitAgent.pane == agent?.pane) continue
        if (splitAgent.status != Home.AgentStatus.BLOCKED) continue
        visit(copy(terminal = terminal.copy(agent = splitAgent, panes = listOf(pane))))
    }
}

class WorkspaceAttention(shown: Set<String>, chats: List<ChatItem>, agents: List<TerminalItem>) {
    val requests = buildList<HomeRow> {
        for (chat in chats) {
            if (chat.computer.device in shown && chat.needsYou) add(HomeRow.Chat(chat))
        }
        for (item in agents) {
            if (item.computer.device in shown) item.forEachRequest { add(HomeRow.AgentTerminal(it)) }
        }
    }
}
