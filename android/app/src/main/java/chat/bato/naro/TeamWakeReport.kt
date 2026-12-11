package chat.bato.naro

internal enum class TeamWakeKind {
    Completed, Failed, Question, Escalation, PlanRejected, Intervention, Timeout, Update,
}

internal data class TeamWakeItem(
    val kind: TeamWakeKind,
    val title: String,
    val member: String,
    val dispatchId: String,
    val body: String,
    val files: List<String>,
    val branch: String,
)

internal data class TeamWakeReport(val items: List<TeamWakeItem>, val unlocked: List<String>) {
    companion object {
        private const val Marker = "[Naro Orchestration Wake — Incoming Worker Updates]"
        private val section = Regex(
            """^###[ \t]+(?:\[([^\]]+)\][ \t]+(.*?)[ \t]+\(`([^`]*)`\)|Unblocked Ready DAG Tasks)[ \t]*\r?$""",
            RegexOption.MULTILINE,
        )
        private val readyTask = Regex("""^[-*]\s+`?task_[\w-]+`?\s*[:：]\s*(.+)$""")

        fun parse(role: String, text: String): TeamWakeReport? {
            if (role != "user" || !text.startsWith(Marker)) return null
            val content = text.removePrefix(Marker)
            val sections = section.findAll(content).toList()
            val items = mutableListOf<TeamWakeItem>()
            val unlocked = mutableListOf<String>()
            sections.forEachIndexed { index, header ->
                val end = sections.getOrNull(index + 1)?.range?.first ?: content.length
                val lines = content.substring(header.range.last + 1, end).lines()
                if (header.groupValues[1].isEmpty()) {
                    unlocked += lines.mapNotNull { readyTask.matchEntire(it.trim())?.groupValues?.get(1) }
                        .map(::plainWakeText)
                } else {
                    items += parseWakeItem(header.groupValues[1], header.groupValues[2], header.groupValues[3], lines)
                }
            }
            return TeamWakeReport(items, unlocked)
        }
    }
}

private val wakeTitlePrefix = Regex(
    """^(?:Completed:\s*|Failed:\s*|Question from\s+|Worker exited with error:\s*|Blocked\s+|用户插话更新[:：]\s*|静默巡检提醒[:：]\s*)""",
)
private val wakeMemberSuffix = Regex("""\s*\(`[^`]*`\)$""")
private val wakeInlineMemberIds = Regex("""（member_id:[^）]*）""")
private val wakeInternalMember = Regex("""(?:member|disp)_[\w-]+""")
private val wakeFileBullet = Regex("""^[-*+]\s+`?([^`]+)`?$""")
private val wakeMetadata = Regex(
    """^(?:[-*]\s+)?(?:\*\*)?(成员|改动文件|Files modified|Worktree changed files|Worktree 分支|Worktree branch|message_id|Dispatch ID|Status)(?:\*\*)?\s*[:：]\s*(?:\*\*)?\s*(.*)$""",
    RegexOption.IGNORE_CASE,
)

private fun parseWakeItem(kindLabel: String, subject: String, actor: String, lines: List<String>): TeamWakeItem {
    val kind = when (kindLabel.substringBefore(" (").uppercase()) {
        "WORKER DONE" -> if (subject.startsWith("Failed:")) TeamWakeKind.Failed else TeamWakeKind.Completed
        "WORKER QUESTION" -> TeamWakeKind.Question
        "WORKER ESCALATION" -> TeamWakeKind.Escalation
        "PLAN REJECTED" -> TeamWakeKind.PlanRejected
        "USER INTERVENTION" -> TeamWakeKind.Intervention
        "WATCHDOG ALERT" -> TeamWakeKind.Timeout
        else -> TeamWakeKind.Update
    }
    val cleanSubject = wakeTitlePrefix.replace(subject, "")
    val title = if (subject.startsWith("Blocked (") && "):" in cleanSubject) {
        cleanSubject.removePrefix("(").substringBeforeLast("):")
    } else cleanSubject
    var member = ""
    var branch = ""
    var readingFiles = false
    val files = linkedSetOf<String>()
    val body = mutableListOf<String>()
    for (line in lines) {
        val trimmed = line.trim()
        if (trimmed.startsWith("Still running (") ||
            trimmed.startsWith("Handle any questions/unblocked tasks above,") ||
            trimmed.startsWith("All dispatched workers have now settled.")) break
        if (kind == TeamWakeKind.Timeout && trimmed.startsWith("请调用 `naro_member_inspect`")) continue

        if (readingFiles) {
            val path = wakeFileBullet.matchEntire(trimmed)?.groupValues?.get(1)?.trim()
            if (path != null && ('/' in path || '.' in path)) {
                files += path
                continue
            }
            if (trimmed.isNotEmpty()) readingFiles = false
        }
        val metadata = wakeMetadata.matchEntire(trimmed)
        if (metadata != null) {
            val (label, value) = metadata.destructured
            val field = label.lowercase()
            when (field) {
                "成员" -> member = plainWakeText(wakeMemberSuffix.replace(value, ""))
                "worktree 分支", "worktree branch" -> if (branch.isEmpty()) branch = value.trim().trim('`')
                "改动文件", "files modified", "worktree changed files" -> {
                    readingFiles = value.isBlank()
                    files += value.split(',').map { it.trim().trim('`') }.filter(String::isNotBlank)
                }
                "status", "dispatch id" -> if (!subject.startsWith("Worker exited with error:")) body += plainWakeText(trimmed)
            }
            continue
        }
        if (trimmed.startsWith("```") || trimmed.startsWith("~~~")) continue
        if (member.isEmpty() && trimmed.startsWith("成员「") && "」（member_id:" in trimmed) {
            member = trimmed.substringAfter("成员「").substringBefore("」")
        }
        val content = wakeInlineMemberIds.replace(trimmed, "")
        val visible = if (wakeInternalMember.matches(member)) content.replace("成员「$member」", "成员") else content
        body += plainWakeText(visible).replace(wakeBullet, "• ")
    }
    val dispatchId = actor.removePrefix("dispatch:").takeIf { actor.startsWith("dispatch:") }.orEmpty()
    return TeamWakeItem(
        kind, plainWakeText(title), member.takeUnless(wakeInternalMember::matches).orEmpty(),
        dispatchId, body.joinToString("\n").trim(), files.toList(), branch,
    )
}

private val wakeHeading = Regex("^#{1,6}\\s+")
private val wakeBullet = Regex("^[-*+]\\s+")
private val wakeLink = Regex("""!?\[([^\]]+)]\([^)]+\)""")
private val wakeEmphasis = Regex("""(?<!\w)(\*\*|__|~~|\*|_)(?=\S)(.+?)(?<=\S)\1(?!\w)""")

private fun plainWakeText(text: String): String = text.trim()
    .replace(wakeHeading, "")
    .replace(wakeLink, "$1")
    .replace(wakeEmphasis, "$2")
    .replace("`", "")
