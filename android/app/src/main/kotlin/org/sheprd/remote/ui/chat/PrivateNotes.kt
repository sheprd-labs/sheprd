package org.sheprd.remote.ui.chat

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import java.text.DateFormat
import java.util.Date
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import org.sheprd.model.AgentRoute
import org.sheprd.model.ChatCommand
import org.sheprd.model.PaneKey
import org.sheprd.model.PrivateNote
import org.sheprd.remote.data.FleetController
import org.sheprd.remote.data.FleetUiState
import org.sheprd.remote.ui.design.BannerCard
import org.sheprd.remote.ui.design.Tokens
import org.sheprd.remote.ui.design.current

@Composable
internal fun PrivateNoteRow(
    note: PrivateNote,
    key: PaneKey,
    fleet: FleetController,
    open: (AgentRoute) -> Unit,
    banner: Boolean = false,
) {
    val scope = rememberCoroutineScope()
    var saving by remember(note.id) { mutableStateOf(false) }
    var problem by remember(note.id) { mutableStateOf<String?>(null) }
    val time = remember(note.postedMs) { DateFormat.getTimeInstance(DateFormat.SHORT).format(Date(note.postedMs)) }
    fun sender(state: FleetUiState) = state.machines.firstOrNull { it.computer.device == key.device }?.home
        ?.workspaces?.asSequence()?.flatMap { it.chats.asSequence() }
        ?.firstOrNull { it.labelTarget == note.from && it.pane != key.pane }
    val action = if (saving) "Saving…" else if (note.pinned) "Unpin" else "Pin"
    val toggle: () -> Unit = {
        if (!saving) {
            saving = true
            problem = null
            scope.launch {
                try {
                    problem = fleet.sendChatCommand(key, ChatCommand.PinPrivateNote(note.id, !note.pinned))
                } finally {
                    saving = false
                }
            }
        }
    }
    Column {
        if (banner) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    "Pinned · ${note.text}",
                    modifier = Modifier.weight(1f),
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    color = Tokens.Tone.merged.current,
                    style = MaterialTheme.typography.bodyMedium,
                )
                TextButton(onClick = toggle, enabled = !saving) { Text(action) }
            }
        } else {
            val senders = remember(fleet, key, note.from) {
                fleet.state.map { sender(it) }.distinctUntilChanged()
            }
            val source by senders.collectAsState(initial = remember(senders) { sender(fleet.state.value) })
            val name = source?.let { it.title.ifBlank { it.agent ?: "Chat" } }
            BannerCard(
                icon = Icons.Default.Lock,
                tone = Tokens.Tone.merged.current,
                title = "Note for you only · $time",
                body = if (source == null && note.agent != null) "${note.text}\nFrom ${note.agent}" else note.text,
                secondaryActionLabel = name?.let { "From $it ↗" },
                onSecondaryAction = source?.let {
                    { open(AgentRoute.Chat(PaneKey(key.device, it.pane), name.orEmpty())) }
                },
                actionLabel = action,
                onAction = toggle,
            )
        }
        problem?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall) }
    }
}
