package org.sheprd.model

import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class PrivateNoteTests {
    @Test fun replayedNotesUseTheSessionMappingEvenWhenItArrivesLater() {
        val payload = """{"change":"private_notes","notes":[{"id":"n","after":31,"from":"chat","posted_ms":1,"text":"Fixed","pinned":false}]}"""
        val live = Transcript(agent = "Claude").applyChange(SheprdJson.decodeFromString(Change.serializer(), payload))
        assertEquals(31L, live.notesForDisplay.single().after)
        val replay = """{"change":"session","session":{"id":"session","restored_entries":{"31":143}}}"""
        val resumed = live.applyChange(SheprdJson.decodeFromString(Change.serializer(), replay))
        assertEquals(143L, resumed.notesForDisplay.single().after)
        assertEquals(31L, resumed.privateNotes.single().after)
    }

    @Test fun privateNotesStayOutsideEntries() {
        val payload = """{"change":"private_notes","notes":[{"id":"cc8dec4b-1aec-48b1-8fee-e1d8b731fe8b","from":"chat","posted_ms":1,"text":"Fixed","pinned":true}]}"""
        val live = Transcript(agent = "Claude").applyChange(SheprdJson.decodeFromString(Change.serializer(), payload))
        assertTrue(live.entries.isEmpty())
        val note = live.privateNotes.single()
        assertEquals("Fixed", note.text)
        val command = ChatCommand.PinPrivateNote(note.id, false).toJsonObject()
        assertEquals(JsonPrimitive("pin_private_note"), command["command"])
        assertEquals(JsonPrimitive(false), command["pinned"])
    }
}
