import SheprdRemoteCore
import SwiftUI

extension ChatTableController {
    /// Insert after the anchor's last block, even if its turn was folded.
    struct NoteRows {
        private var remaining: ArraySlice<(note: PrivateNote, after: EntryId?)>

        private let readOnly: Bool

        init(_ notes: [(note: PrivateNote, after: EntryId?)], readOnly: Bool) {
            self.readOnly = readOnly
            remaining = notes[...]
        }

        mutating func insert(before entry: EntryId?, append: (String, ItemKind, Int) -> Void) {
            while let (note, after) = remaining.first {
                if let entry, let after, after >= entry { break }
                remaining.removeFirst()
                append("private-note/\(note.id)", .privateNote(note, readOnly: readOnly),
                       [note.hashValue, readOnly.hashValue].hashValue)
            }
        }
    }
}

struct ChatNoteRow: View {
    let note: PrivateNote
    let key: PaneKey
    let readOnly: Bool
    var banner = false
    @Environment(AppModel.self) private var model
    @State private var saving = false
    @State private var problem: String?

    private var source: Home.ChatRow? {
        guard !LockState.shared.hidesNames,
              let home = model.fleet.machines.first(where: { $0.id == key.device })?.home else { return nil }
        return home.workspaces.lazy.flatMap(\.chats).first { $0.labelTarget == note.from && $0.pane != key.pane }
    }

    private func toggle() {
        guard !readOnly, !saving else { return }
        saving = true
        problem = nil
        Task {
            problem = await model.fleet.send(.pinPrivateNote(id: note.id, pinned: !note.pinned), to: key)
            saving = false
        }
    }

    var body: some View {
        let date = Date(timeIntervalSince1970: Double(note.postedMs) / 1000)
        let time = date.formatted(date: .omitted, time: .shortened)
        let action = saving ? "Saving…" : note.pinned ? "Unpin" : "Pin"
        VStack(alignment: .leading, spacing: Tokens.Space.s) {
            if banner {
                HStack {
                    Label(note.text, systemImage: "pin.fill")
                        .font(.subheadline.weight(.medium))
                        .lineLimit(2)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if !readOnly {
                        Button(action, action: toggle)
                            .disabled(saving)
                            .frame(minHeight: Tokens.Size.tapTargetIOS)
                    }
                }
                .padding(.horizontal, Tokens.Space.m)
                .background(Tokens.Tone.merged.opacity(Tokens.Opacity.bannerFill))
            } else {
                BannerCard(
                    symbol: "lock.fill", tint: Tokens.Tone.merged,
                    title: "Note for you only · \(time)", message: note.text,
                    secondary: readOnly ? nil : SurfaceAction(label: action, perform: toggle)
                )
                if let source {
                    let name = source.title.isEmpty ? (source.agent ?? "Chat") : source.title
                    RouteLink(.chat(PaneKey(device: key.device, pane: source.pane), title: name)) {
                        Label("From \(name)", systemImage: "arrow.up.right")
                            .font(.subheadline).lineLimit(1).frame(minHeight: Tokens.Size.tapTargetIOS)
                    }
                } else if let agent = note.agent {
                    Text("From \(agent)").font(.footnote).foregroundStyle(.secondary)
                }
            }
            if let problem { Text(problem).font(.footnote).foregroundStyle(.red) }
        }
    }
}
