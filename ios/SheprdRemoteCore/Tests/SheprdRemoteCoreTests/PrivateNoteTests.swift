import Foundation
import Testing
@testable import SheprdRemoteCore

struct PrivateNoteTests {
    @Test func notesStayOutsideTheConversation() throws {
        let payload = #"{"change":"private_notes","notes":[{"id":"cc8dec4b-1aec-48b1-8fee-e1d8b731fe8b","from":"chat","posted_ms":1,"text":"Fixed","pinned":true}]}"#
        var live = Transcript(agent: "Claude")
        try live.apply(JSONDecoder().decode(Change.self, from: Data(payload.utf8)))
        #expect(live.entries.isEmpty)
        let note = try #require(live.privateNotes.first)
        #expect(note.text == "Fixed")
        let data = try JSONEncoder().encode(ChatCommand.pinPrivateNote(id: note.id, pinned: false))
        let sent = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
        #expect(sent["command"] as? String == "pin_private_note")
        #expect(sent["pinned"] as? Bool == false)
    }
}
