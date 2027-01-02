import SheprdRemoteCore
import SwiftUI

extension Home {
    /// The app badge (waiting) also includes unread replies. Only count requests the list can open.
    @MainActor
    func requestCount(on computer: Computer, pending: PendingCommands) -> Int {
        var count = 0
        for workspace in workspaces {
            for chat in workspace.chats {
                var item = ChatItem(computer: computer, workspace: workspace, chat: chat)
                if let question = chat.summary?.question {
                    item.answered = pending.answered(item.key, permission: question.id)
                }
                if item.needsYou { count += 1 }
            }
            for terminal in workspace.terminals {
                TerminalItem(computer: computer, workspace: workspace, terminal: terminal)
                    .forEachRequest { _ in count += 1 }
            }
        }
        return count
    }
}

private extension TerminalItem {
    func forEachRequest(_ visit: (TerminalItem) -> Void) {
        if needsYou && terminal.agentPane != nil { visit(self) }
        for pane in terminal.panes {
            guard let splitAgent = pane.agent, splitAgent.pane == pane.pane, splitAgent.pane != agent?.pane,
                  splitAgent.status == .blocked else { continue }
            var split = terminal
            split.agent = splitAgent
            split.panes = [pane]
            visit(TerminalItem(computer: computer, workspace: workspace, terminal: split))
        }
    }
}

struct WorkspaceAttention {
    enum Scope: Equatable {
        case shown
        case computer(String)
    }

    private(set) var requests: [HomeRow] = []

    init(scope: Scope, shown: Set<String>, chats: [ChatItem], agents: [TerminalItem]) {
        func includes(_ device: String) -> Bool {
            shown.contains(device) && (scope == .shown || scope == .computer(device))
        }
        for item in chats where includes(item.computer.device) && item.needsYou {
            requests.append(.chat(item))
        }
        for item in agents where includes(item.computer.device) {
            item.forEachRequest { requests.append(.agent($0)) }
        }
    }
}

extension HomeRow {
    /// Home identifies a terminal tab. Needs You can show several of its panes.
    var attentionID: String {
        guard case let .agent(item) = self, let pane = item.terminal.agentPane else { return id }
        return "\(id)/\(pane.pane)"
    }
}

struct WorkspaceAttentionList: View {
    @Environment(AppModel.self) private var model
    let scope: WorkspaceAttention.Scope

    var body: some View {
        let computers = model.shownComputers
        let attention = WorkspaceAttention(
            scope: scope,
            shown: model.tagFilter.shown(among: computers),
            chats: model.fleet.chatItems,
            agents: model.fleet.terminalItems
        )
        List {
            if case let .computer(device) = scope, let computer = computers.first(where: { $0.device == device }) {
                Label(model.displayName(computer), systemImage: "desktopcomputer")
                    .font(.headline)
            }
            requests(attention.requests)
        }
        .overlay {
            if attention.requests.isEmpty {
                ContentUnavailableView("Nothing needs you", systemImage: "checkmark.circle",
                                       description: Text("Agents waiting for your input appear here."))
            }
        }
    }

    @ViewBuilder
    private func requests(_ rows: [HomeRow]) -> some View {
        if !rows.isEmpty {
            Section("Waiting for you") {
                ForEach(rows, id: \.attentionID) { row in
                    switch row {
                    case let .chat(item):
                        RouteLink(.chat(item.key, title: item.chat.title)) { ChatRowLabel(item: item) }
                    case let .agent(item):
                        if let route = item.route {
                            RouteLink(route) { AgentTerminalRowLabel(item: item) }
                        }
                    }
                }
            }
        }
    }
}
