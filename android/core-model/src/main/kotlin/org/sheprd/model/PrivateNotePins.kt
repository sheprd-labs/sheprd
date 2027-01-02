package org.sheprd.model

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** A pane has one pin. Its banner and all its rows share the same pending command. */
class PrivateNotePins(
    private val scope: CoroutineScope,
    private val send: suspend (PaneKey, ChatCommand.PinPrivateNote) -> String?,
) {
    data class State(val id: String, val problem: String? = null) {
        val saving: Boolean get() = problem == null
    }

    private val changes = MutableStateFlow<Map<PaneKey, State>>(emptyMap())
    val states = changes.asStateFlow()

    fun toggle(key: PaneKey, note: PrivateNote) {
        val command = ChatCommand.PinPrivateNote(note.id, !note.pinned)
        changes.update { current ->
            if (current[key]?.saving == true) return
            current + (key to State(command.id))
        }
        scope.launch {
            val problem = send(key, command)
            changes.update { current ->
                val rest = current - key
                if (problem == null) return@update rest
                // Bound errors left behind by closed chats, keeping every pending command.
                val failures = rest.filterValues { !it.saving }
                val kept = if (failures.size >= 32) rest - failures.keys.first() else rest
                kept + (key to State(command.id, problem))
            }
        }
    }
}
