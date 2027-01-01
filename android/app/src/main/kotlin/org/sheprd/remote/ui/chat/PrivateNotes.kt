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
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import java.text.DateFormat
import java.util.Date
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import org.sheprd.model.AgentRoute
import org.sheprd.model.PaneKey
import org.sheprd.model.PrivateNote
import org.sheprd.model.PrivateNotePins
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
    readOnly: Boolean,
    pin: PrivateNotePins.State?,
    banner: Boolean = false,
) {
    val saving = pin?.saving == true
    val problem = pin?.takeIf { it.id == note.id }?.problem
    val time = remember(note.postedMs) { DateFormat.getTimeInstance(DateFormat.SHORT).format(Date(note.postedMs)) }
    fun sender(state: FleetUiState) = state.machines.firstOrNull { it.computer.device == key.device }?.home
        ?.workspaces?.asSequence()?.flatMap { it.chats.asSequence() }
        ?.firstOrNull { it.labelTarget == note.from && it.pane != key.pane }
    val action = when {
        readOnly || (saving && pin?.id != note.id) -> null
        saving -> "Saving…"
        note.pinned -> "Unpin"
        else -> "Pin"
    }
    val toggle = { if (!readOnly && !saving) fleet.notePins.toggle(key, note) }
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
                if (action != null) TextButton(onClick = toggle, enabled = !saving) { Text(action) }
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
                actionLabel = action,
                onAction = toggle.takeIf { action != null },
            )
            source?.let { chat ->
                TextButton(onClick = { open(AgentRoute.Chat(PaneKey(key.device, chat.pane), name.orEmpty())) }) {
                    Text("From $name ↗", maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
        }
        problem?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall) }
    }
}
