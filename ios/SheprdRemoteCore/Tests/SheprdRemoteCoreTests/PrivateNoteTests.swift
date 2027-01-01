import Foundation
import Testing
@testable import SheprdRemoteCore

struct PrivateNoteTests {
    @Test func replayedNotesFollowTheSessionMappingEvenWhenItArrivesLater() throws {
        var live = Transcript(agent: "Claude")
        let payload = #"{"change":"private_notes","notes":[{"id":"cc8dec4b-1aec-48b1-8fee-e1d8b731fe8b","after":31,"from":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","posted_ms":1,"text":"Fixed","pinned":false}]}"#
        try live.apply(JSONDecoder().decode(Change.self, from: Data(payload.utf8)))
        #expect(live.notesForDisplay.first?.after == 31)
        let replay = #"{"change":"session","session":{"id":"session","restored_entries":{"31":143}}}"#
        try live.apply(JSONDecoder().decode(Change.self, from: Data(replay.utf8)))
        #expect(live.notesForDisplay.first?.after == 143)
        #expect(live.privateNotes.first?.after == 31)
        let omitted = #"{"change":"session","session":{"id":"s","restored_entries":{"30":142,"32":144}}}"#
        try live.apply(JSONDecoder().decode(Change.self, from: Data(omitted.utf8)))
        #expect(live.notesForDisplay.first?.after == 142)
        #expect(live.privateNotes.first?.after == 31)
        let newer = #"{"change":"session","session":{"id":"s","restored_entries":{"20":28}}}"#
        try live.apply(JSONDecoder().decode(Change.self, from: Data(newer.utf8)))
        #expect(live.notesForDisplay.first?.after == 31)
    }

    @Test func notesStayOutsideTheConversation() throws {
        let payload = #"{"change":"private_notes","notes":[{"id":"cc8dec4b-1aec-48b1-8fee-e1d8b731fe8b","from":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","posted_ms":1,"text":"Fixed","pinned":true}]}"#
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
