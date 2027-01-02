package org.sheprd.model

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class PrivateNoteTests {
    @Test fun replayedNotesUseTheSessionMappingEvenWhenItArrivesLater() {
        val payload = """{"change":"private_notes","notes":[{"id":"cc8dec4b-1aec-48b1-8fee-e1d8b731fe8b","after":31,"from":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","posted_ms":1,"text":"Fixed","pinned":false}]}"""
        val live = Transcript(agent = "Claude").applyChange(SheprdJson.decodeFromString(Change.serializer(), payload))
        assertEquals(31L, live.notesForDisplay.single().after)
        val replay = """{"change":"session","session":{"id":"session","restored_entries":{"31":143}}}"""
        val resumed = live.applyChange(SheprdJson.decodeFromString(Change.serializer(), replay))
        assertEquals(143L, resumed.notesForDisplay.single().after)
        assertEquals(31L, resumed.privateNotes.single().after)
        val omitted = live.copy(session = SessionInfo(id = "s", restoredEntries = mapOf(30L to 142L, 32L to 144L)))
        assertEquals(142L, omitted.notesForDisplay.single().after)
        val later = omitted.copy(privateNotes = listOf(live.privateNotes.single().copy(after = 150L)))
        assertEquals(150L, later.notesForDisplay.single().after)
    }

    @Test fun pinIsSharedAcrossRowsUntilTheCommandFinishes() = runBlocking {
        val key = PaneKey("host", "chat")
        val note = PrivateNote("cc8dec4b-1aec-48b1-8fee-e1d8b731fe8b", from = "A".repeat(43), text = "Fixed", postedMs = 1, pinned = true)
        val release = CompletableDeferred<Unit>()
        val sent = mutableListOf<ChatCommand.PinPrivateNote>()
        val pins = PrivateNotePins(this) { _, command ->
            sent += command
            release.await()
            if (sent.size == 1) "Offline" else null
        }
        pins.toggle(key, note)
        assertEquals(true, pins.states.value[key]?.saving)
        pins.toggle(key, note)
        release.complete(Unit)
        withTimeout(5_000) { pins.states.first { it[key]?.problem == "Offline" } }
        assertEquals(listOf(ChatCommand.PinPrivateNote(note.id, false)), sent)
        pins.toggle(key, note)
        withTimeout(5_000) { pins.states.first { it.isEmpty() } }
        assertEquals(2, sent.size)
    }

    @Test fun privateNotesStayOutsideEntries() {
        val payload = """{"change":"private_notes","notes":[{"id":"cc8dec4b-1aec-48b1-8fee-e1d8b731fe8b","from":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","posted_ms":1,"text":"Fixed","pinned":true}]}"""
        val live = Transcript(agent = "Claude").applyChange(SheprdJson.decodeFromString(Change.serializer(), payload))
        assertTrue(live.entries.isEmpty())
        val note = live.privateNotes.single()
        assertEquals("Fixed", note.text)
        val command = ChatCommand.PinPrivateNote(note.id, false).toJsonObject()
        assertEquals(JsonPrimitive("pin_private_note"), command["command"])
        assertEquals(JsonPrimitive(false), command["pinned"])
    }
}
