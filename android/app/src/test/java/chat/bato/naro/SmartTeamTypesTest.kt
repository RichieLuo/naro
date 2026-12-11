package chat.bato.naro

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import org.junit.Assert.*
import org.junit.Test

class SmartTeamTypesTest {
    private val role = TeamRole("dev", "Developer", "codex", "working", "latest", "member")
    private val task = TeamTask("task-2", "Review", "completed")
    private val latest = TeamDispatch("latest", "task-3", "codex", "member", "run-worker", "running", memberId = role.id)

    private fun snapshot(revision: Long, role: TeamRole = this.role) = TeamRun(
        "run", revision, "codex", "native", "conversation", "master-run", "/project",
        "active", "team", null, null, listOf(task), listOf(latest),
        TeamOrg("team", "Engineering", "coordinating", "codex", "", "coordinating", listOf(role)),
    )

    @Test fun mergesSnapshotsByRevisionAndRemovesMissingRuns() {
        val active = snapshot(4)
        val stale = snapshot(2, role.copy(status = "completed"))
        assertEquals(listOf(active), mergeTeamRuns(listOf(active), listOf(stale)))
        assertEquals(listOf(active), mergeTeamRuns(emptyList(), listOf(stale, active)))
        assertEquals(emptyList<TeamRun>(), mergeTeamRuns(listOf(active), emptyList()))
        assertTrue(active.matches("claude", "conversation"))
        assertFalse(active.matches("claude", "native"))
        assertTrue(active.matches("codex", "native"))
    }

    @Test fun resolvesWaitingBeforeWorkingAndCompletion() {
        val org = requireNotNull(snapshot(1).org)
        assertEquals(SmartTeamOrgTabStatus.Planning, SmartTeamOrgTabStatus.resolve(null))
        assertEquals(SmartTeamOrgTabStatus.Working(1), SmartTeamOrgTabStatus.resolve(org))
        assertEquals(
            SmartTeamOrgTabStatus.Waiting(1),
            SmartTeamOrgTabStatus.resolve(org.copy(stage = "completed", roles = listOf(role.copy(attention = true)))),
        )
        assertEquals(
            SmartTeamOrgTabStatus.Completed,
            SmartTeamOrgTabStatus.resolve(org.copy(stage = "completed", roles = listOf(role.copy(status = "completed")))),
        )
        assertEquals(SmartTeamStatusKind.Failed, SmartTeamStatusKind.resolve("failed", true))
        assertEquals(SmartTeamStatusKind.Waiting, SmartTeamStatusKind.resolve("waiting_answer"))
    }

    @Test fun fallsBackToTheRolesPersistentConversationOnlyForItsDispatch() {
        val detail = SmartTeamTaskDetail(role, task)
        val exact = latest.copy(id = "exact", taskId = task.id, status = "completed")
        assertEquals(exact, detail.dispatch(listOf(exact, latest)))
        assertEquals(latest, detail.dispatch(listOf(exact.copy(cleared = true), latest)))
        assertNull(detail.dispatch(listOf(latest.copy(sessionId = "different"))))
        assertNull(detail.dispatch(listOf(latest.copy(memberId = "different"))))
        assertNull(detail.dispatch(listOf(latest.copy(cleared = true))))
        assertEquals("codex:member", latest.sessionKey)
    }

    @Test fun waitingTasksDoNotFallBackToTheRolesPreviousDispatch() {
        for (status in listOf("waiting_deps", "ready", "pending")) {
            val detail = SmartTeamTaskDetail(role, task.copy(status = status))
            assertNull(status, detail.dispatch(listOf(latest)))
        }
    }

    @Test fun memberSessionMatchingKeepsProvidersWithTheSameIdSeparate() {
        val memberKeys = setOf(requireNotNull(latest.sessionKey))
        val member = ConversationTarget(provider = latest.provider, id = latest.sessionId)
        assertTrue(matchesTeamMemberSession(member, memberKeys))
        assertFalse(matchesTeamMemberSession(member.copy(provider = "claude"), memberKeys))
        assertTrue(matchesTeamMemberSession(member.copy(provider = ""), memberKeys))
        assertFalse(matchesTeamMemberSession(member.copy(provider = "", id = ""), memberKeys))
    }

    @Test fun locatesTaskRoundByExactIdThenWholeTokenThenTitle() {
        val messages = listOf(
            "assistant" to "Task (`task-2`)",
            "user" to "Review task-20",
            "user" to "Task task-2",
            "user" to "Task (`task-2`)",
        )
        assertEquals(3, findTeamTaskMessageIndex(messages, task.id, task.title))
        assertEquals(2, findTeamTaskMessageIndex(messages.take(3), task.id, task.title))
        assertEquals(1, findTeamTaskMessageIndex(messages.take(2), task.id, task.title))
        assertNull(findTeamTaskMessageIndex(messages.take(2), task.id, ""))
        assertNull(findTeamTaskMessageIndex(messages, "", ""))
    }

    @Test fun parsesDispatchTitleAndTaskWithoutThePreamble() {
        val dispatch = """
            [Naro Dispatched Worker]
            You are a dispatched worker agent inside Naro.
            - Task: Review (Android) (`task-2`)
            - Dispatch ID: `disp-2`
            - Workspace: shared

            ## Worker Protocol
            Finish the task.
            ## After Calling `naro_worker_done`
            End your turn.
            === 角色设定 ===
            Android engineer

            === TASK ===
            ### Verify sync
            - Check the member conversation.
        """.trimIndent().replace("\n", "\r\n")
        assertEquals(
            TeamMasterMessage(
                TeamMasterMessageKind.Dispatch,
                "### Verify sync\n- Check the member conversation.",
                title = "Review (Android)",
                taskId = "task-2",
            ),
            TeamMasterMessage.parse("user", dispatch),
        )
        val turns = listOf("user" to "I mentioned (`task-2`)", "assistant" to "Ready", "user" to dispatch)
        assertEquals(2, findTeamTaskMessageIndex(turns, task.id, task.title))
    }

    @Test fun parsesReworkWithoutTheFooter() {
        val text = "[Master 返工要求]\n修复状态恢复。\n\n请按上述要求修改，完成后重新调用 naro_worker_done 汇报。"
        assertEquals(TeamMasterMessage(TeamMasterMessageKind.Rework, "修复状态恢复。"), TeamMasterMessage.parse("user", text))
    }

    @Test fun parsesAdditionalInstructionsWithoutRemovingQuotedFooterInsideTheBody() {
        val footer = "When finished, report via `naro_worker_done`."
        val body = "Keep this example:\n$footer\nThen verify reconnect."
        assertEquals(
            TeamMasterMessage(TeamMasterMessageKind.Instruction, body),
            TeamMasterMessage.parse("user", "[Coordinator Message]\n$body\n\n$footer\n"),
        )
    }

    @Test fun parsesAnswerWithoutTheFooter() {
        val text = "[Coordinator Answer to your question]\n使用当前会话。\n\n" +
            "Continue your task and report via `naro_worker_done` when finished."
        assertEquals(TeamMasterMessage(TeamMasterMessageKind.Answer, "使用当前会话。"), TeamMasterMessage.parse("user", text))
    }

    @Test fun onlyRecognizesProtocolHeadersAtTheStartOfUntaggedUserMessages() {
        val text = "[Coordinator Message]\nVerify reconnect.\n\nWhen finished, report via `naro_worker_done`."
        assertNull(TeamMasterMessage.parse("assistant", text))
        assertNull(TeamMasterMessage.parse("user", text, clientMessageId = "direct-message"))
        assertNull(TeamMasterMessage.parse("user", "I received this:\n$text"))
        assertNull(TeamMasterMessage.parse("user", "[Coordinator Message] is a label."))
        assertNull(TeamMasterMessage.parse("user", "[Coordinator Message]\nVerify reconnect."))
        assertNull(TeamMasterMessage.parse("user", "[Naro Dispatched Worker]\n- Task: Review (`task-2`)"))
        assertNull(TeamMasterMessage.parse("user", "Verify reconnect."))
    }

    @Test fun pulsesOnlyWhenAWorkingOrWaitingRoleCompletes() {
        val tracker = TeamPulseTracker()
        val finished = role.copy(status = "completed")
        tracker.track(listOf(snapshot(1, finished)), 100)
        assertTrue(tracker.deadlines.isEmpty())
        tracker.track(listOf(snapshot(2, role.copy(status = "waiting_user"))), 200)
        tracker.track(listOf(snapshot(3, finished)), 400)
        assertEquals(2600L, tracker.deadlines["run" to role.id])
        tracker.track(listOf(snapshot(3, finished)), 800)
        assertEquals(2600L, tracker.deadlines["run" to role.id])
        tracker.track(listOf(snapshot(3, finished)), 2600)
        assertTrue(tracker.deadlines.isEmpty())
    }

    @Test fun parsesWakeReportsWithoutDisplayingProtocolMetadata() {
        val wake = """
            [Naro Orchestration Wake — Incoming Worker Updates]

            ### [WORKER DONE] Completed: **修复同步** (`dispatch:disp_1`)
            - 成员: Android (`member_1`)
            - 改动文件: android/A.kt, android/B.kt
            - Worktree 分支: `worker/android`
            ## 交付结果
            - 修复了 `sync_task` 从后台恢复的流程。
            **Files modified:**
            - `android/A.kt`
            - `android/B.kt`
            Files modified: android/A.kt, android/B.kt
            Worktree branch: `worker/android`
            Worktree changed files: android/B.kt, android/C.kt

            ### [WORKER DONE] Failed: iOS 验证 (`dispatch:disp_2`)
            未检测到设备。

            ### Unblocked Ready DAG Tasks
            - `task_123`: **验证构建**
            - `task_xyz`: 复核变更

            Still running (1): Release [running]
            Handle any questions/unblocked tasks above, then end your turn; Naro will wake you when remaining workers finish.
        """.trimIndent()

        val report = requireNotNull(TeamWakeReport.parse("user", wake.replace("\n", "\r\n")))
        assertEquals(listOf("验证构建", "复核变更"), report.unlocked)
        val (success, failure) = report.items
        assertEquals(TeamWakeKind.Completed, success.kind)
        assertEquals("修复同步", success.title)
        assertEquals("Android", success.member)
        assertEquals("disp_1", success.dispatchId)
        assertEquals("worker/android", success.branch)
        assertEquals(listOf("android/A.kt", "android/B.kt", "android/C.kt"), success.files)
        assertEquals("交付结果\n• 修复了 sync_task 从后台恢复的流程。", success.body)
        assertEquals(TeamWakeKind.Failed, failure.kind)
        assertEquals("iOS 验证", failure.title)
        assertEquals("未检测到设备。", failure.body)
        assertNull(TeamWakeReport.parse("assistant", wake))
        assertNull(TeamWakeReport.parse("user", "Quoted by the user: $wake"))
    }

    @Test fun parsesWakeKindsAndStripsActionInstructionsFromTheVisibleBody() {
        val report = requireNotNull(TeamWakeReport.parse("user", """
            [Naro Orchestration Wake — Incoming Worker Updates]
            ### [WORKER QUESTION (reply with naro_reply)] Question from 测试 (`dispatch:disp_3`)
            - message_id: `msg_3`
            请提供构建参数。
            ### [WORKER ESCALATION] Blocked (发布): 无设备 (`dispatch:disp_4`)
            无设备
            ### [PLAN REJECTED (revise and re-propose with naro_team_propose_plan)] 方案被用户驳回 (`user`)
            **改用现有入口。**
            ### [USER INTERVENTION (user steered a member sub-session directly)] 用户插话更新：更新测试 (`user`)
            成员「Android」（member_id: `member_android`，dispatch_id: `disp_5`）的子会话已被用户直接插话并完成本轮。
            改动文件：android/Test.kt
            Worktree 分支：`worker/android`
            ### [WATCHDOG ALERT (member silent — inspect with naro_member_inspect, then nudge/stop or inform the user)] 静默巡检提醒：Web (`user`)
            成员「Web」（member_id: `member_web`，dispatch_id: `disp_6`）已静默约 90 秒。
            最近进展：等待构建
            请调用 `naro_member_inspect` 查看该成员的会话与改动详情，然后决定下一步。
            ### [WORKER ESCALATION] Worker exited with error: 打包 (`dispatch:disp_7`)
            Error: 环境异常
            Dispatch ID: disp_7
            Status: failed
            All dispatched workers have now settled. Synthesize outcomes, evidence, modified files, and any blockers concisely for the user.
        """.trimIndent()))

        assertEquals(listOf(TeamWakeKind.Question, TeamWakeKind.Escalation, TeamWakeKind.PlanRejected,
            TeamWakeKind.Intervention, TeamWakeKind.Timeout, TeamWakeKind.Escalation), report.items.map { it.kind })
        assertEquals(listOf("测试", "发布", "方案被用户驳回", "更新测试", "Web", "打包"), report.items.map { it.title })
        assertEquals("请提供构建参数。", report.items[0].body)
        assertEquals("无设备", report.items[1].body)
        assertEquals("改用现有入口。", report.items[2].body)
        assertEquals("Android", report.items[3].member)
        assertEquals(listOf("android/Test.kt"), report.items[3].files)
        assertEquals("成员「Web」已静默约 90 秒。\n最近进展：等待构建", report.items[4].body)
        assertEquals("Error: 环境异常", report.items[5].body)
    }

    @Test fun taskCompletionWhileRoleStillWorkingExpiresAndCanReplayAfterRework() {
        val tracker = TeamPulseTracker()
        val first = task.copy(id = role.id)
        val second = task.copy(status = "reworking")
        fun run(revision: Long, vararg tasks: TeamTask) = snapshot(revision, role.copy(tasks = tasks.toList()))

        tracker.track(listOf(run(1, first, second)), 100)
        assertTrue(tracker.taskDeadlines.isEmpty())
        tracker.track(listOf(run(2, first.copy(status = "ready"), second)), 200)
        tracker.track(listOf(run(3, first, task)), 400)
        assertEquals(mapOf(("run" to first.id) to 2600L, ("run" to task.id) to 2600L), tracker.taskDeadlines)
        assertTrue(tracker.deadlines.isEmpty())
        tracker.track(listOf(run(4, first, second)), 800)
        assertEquals(mapOf(("run" to first.id) to 2600L), tracker.taskDeadlines)
        tracker.track(listOf(run(5, first, task)), 900)
        assertEquals(3100L, tracker.taskDeadlines["run" to task.id])
        tracker.track(listOf(run(5, first, task)), 2600)
        assertEquals(mapOf(("run" to task.id) to 3100L), tracker.taskDeadlines)
        tracker.track(emptyList(), 2700)
        assertTrue(tracker.taskDeadlines.isEmpty())
        tracker.track(listOf(run(5, first, task)), 2800)
        assertTrue(tracker.taskDeadlines.isEmpty())
    }

    @Test fun orgCurvesConnectCardEdgesWithinTheirGutters() {
        val master = Rect(30f, 0f, 180f, 60f)
        val firstRole = Rect(30f, 74f, 180f, 124f)
        val secondRole = Rect(30f, 238f, 180f, 288f)
        val first = teamRolePath(master, firstRole, 0, 2)
        val second = teamRolePath(master, secondRole, 1, 2)
        assertTrue(second.start.y < first.start.y)
        for ((curve, roleBounds) in listOf(first to firstRole, second to secondRole)) {
            assertEquals(master.left, curve.start.x, 0f)
            assertTrue(curve.start.y in master.center.y..master.bottom)
            assertEquals(roleBounds.centerLeft, curve.end)
            assertEquals(curve.start.y, curve.control1.y, 0f)
            assertEquals(curve.end.y, curve.control2.y, 0f)
            assertTrue((1..63).all { curve.pointAt(it / 64f).x in 3.5f..<master.left })
        }

        val taskCenters = listOf(Offset(54f, 151f), Offset(54f, 200f))
        val taskCurves = taskCenters.map { teamTaskPath(firstRole, it) }
        for ((index, curve) in taskCurves.withIndex()) {
            assertEquals(firstRole.bottom, curve.start.y, 0f)
            assertTrue(curve.start.x in firstRole.left..<taskCenters[index].x)
            assertEquals(taskCenters[index], curve.end)
            assertEquals(curve.start.x, curve.control1.x, 0f)
            assertEquals(curve.end.y, curve.control2.y, 0f)
            assertTrue((1..63).all { curve.pointAt(it / 64f).x in firstRole.left..<taskCenters[index].x })
        }
        assertNotEquals(taskCurves.first().pointAt(0.5f), taskCurves.last().pointAt(0.5f))
    }

    @Test fun orgPulsesTravelEqualArcDistancesAndReachExactEndpoints() {
        val master = Rect(30f, 0f, 180f, 60f)
        val roleBounds = Rect(30f, 74f, 180f, 124f)
        val curves = listOf(
            teamRolePath(master, roleBounds, 0, 1),
            teamRolePath(master, roleBounds.translate(Offset(0f, 3000f)), 4, 5),
            teamTaskPath(roleBounds, Offset(54f, 151f)),
            teamTaskPath(roleBounds, Offset(54f, 520f)),
        )
        for (curve in curves) {
            assertEquals(curve.start, teamPulsePoint(curve, 0f))
            assertEquals(curve.end, teamPulsePoint(curve, 1f))
            val reference = (0..4096).map { curve.pointAt(it / 4096f) }
            val distances = reference.zipWithNext { start, end -> (end - start).getDistance() }
                .runningFold(0f, Float::plus)
            val total = distances.last()
            for (step in 1..19) {
                val fraction = step / 20f
                val next = distances.indexOfFirst { it >= total * fraction }
                val segmentFraction = (total * fraction - distances[next - 1]) / (distances[next] - distances[next - 1])
                val expected = reference[next - 1] + (reference[next] - reference[next - 1]) * segmentFraction
                val error = (teamPulsePoint(curve, fraction) - expected).getDistance()
                assertTrue("Pulse at fraction $fraction was $error px from the arc-length reference", error < total * 0.0003f)
            }
        }
    }

    @Test fun orgCompletionMakesTwoReverseTripsOnTheExecutionCurve() {
        val master = Rect(30f, 0f, 180f, 60f)
        val roleBounds = Rect(30f, 74f, 180f, 124f)
        val curves = listOf(teamRolePath(master, roleBounds, 0, 1), teamTaskPath(roleBounds, Offset(54f, 151f)))
        for (curve in curves) {
            for (lapStart in listOf(200L, 1300L)) {
                val startPhase = requireNotNull(TeamPulseTracker.completionPhase(lapStart, 2400L))
                assertEquals(curve.end, teamPulsePoint(curve, startPhase))
                for (step in 1..3) {
                    val forward = TeamPulseTracker.executionPhase(step * 350L, 0)
                    val reverse = requireNotNull(TeamPulseTracker.completionPhase(lapStart + (4 - step) * 275L, 2400L))
                    assertEquals(teamPulsePoint(curve, forward), teamPulsePoint(curve, reverse))
                }
            }
            val last = teamPulsePoint(curve, requireNotNull(TeamPulseTracker.completionPhase(2399L, 2400L)))
            assertTrue((last - curve.start).getDistance() < 0.1f)
        }
        assertNull(TeamPulseTracker.completionPhase(199, 2400))
        assertNull(TeamPulseTracker.completionPhase(2400, 2400))
        assertNotEquals(TeamPulseTracker.executionPhase(200, 0), TeamPulseTracker.executionPhase(200, 1))
    }
}
