import SheprdRemoteCore
import SwiftUI

/// Long-press a workspace pill to open another active chat in that workspace.
struct WorkspaceChatSwitcher<Content: View>: View {
    @Environment(AppModel.self) private var model
    @Environment(\.stackPush) private var stackPush
    let device: String
    let workspace: String
    let pane: String
    let label: Content

    var body: some View {
        label.contextMenu {
            if let stackPush, !LockState.shared.hidesNames {
                let chats = model.fleet.chatItems.filter {
                    $0.key.device == device && $0.workspace.id == workspace
                        && $0.key.pane != pane && $0.inboxFolder == .active
                }
                ForEach(chats) { item in
                    let name = RowText.title(of: item)
                    Button {
                        stackPush.push(.chat(item.key, title: name))
                    } label: {
                        Label(name, systemImage: item.needsYou ? "questionmark.bubble" : item.unread ? "envelope.badge" : "bubble.left")
                    }
                }
            }
        }
    }
}
