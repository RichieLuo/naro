# Naro 会话内按需帮手契约 v3（2026-12-01）

这是全新的普通会话协作功能，不提供旧团队的历史入口、模板API、角色映射或迁移层。当前智能体正常使用自己的文件、Shell和原生子代理；无需计划JSON、任务图或固定审查。

## 普通会话与授权

`POST /api/runs` 的原有字段保持不变，可选追加 `collaboration`：

```json
{"scope":"turn","profiles":[{"id":"optional-stable-id","name":"可选名称","provider":"claude","model":null,"reasoning_effort":null,"fast_mode":null,"permission_mode":null,"read_only":true,"purpose":"可选用途"}],"max_helpers":3,"max_attempts":6,"timeout_seconds":900}
```

- scope只允许turn（本次原生轮次）或session（当前原生会话，非永久/非全项目）。没有授权不向当前智能体提供调度工具，不启动帮手。session授权可在已有会话后续轮次复用；停止/禁用会撤销，重启需重新确认。
- profiles至少1项，不要求姓名、role、能力清单或模型。null表示使用CLI默认（权限null使用明确的原生单次审批默认，不继承普通会话bypass）。所有具体选项来自 `/api/models/{provider}?settings=true` 和`/api/helper-options-capabilities.permission_modes`。
- 首次确认须展示配置来源（CLI默认或本次明确选择）、账号用量提示、原生权限仍适用、保存范围。授权不是立即派工。
- `GET /api/helper-profiles` 返回已保存的 `Profile[]`；`POST /api/helper-profiles` `{operation_id,profile}` 返回保存后的Profile，校验真实目录、幂等，不派工也不建立授权。远程读取/保存同样受文件和Git隐私约束。
- `GET /api/collaboration-capabilities` 返回 `{engines:[{provider,can_call_helpers,can_be_helper,read_only,reason}],limits:{max_helpers,max_attempts,concurrency,timeout_seconds}}`，仅展示真实接入能力。

## 宿主权威状态

`GET /api/collaborations` → `Collaboration[]`，可以按 `run_id` 或 `provider` + `session_id` 过滤。用于普通会话内活动及侧栏过滤，不能用客户端自行派工。

Collaboration：`{id,parent_run_id,parent_provider,parent_session_id,cwd,scope,status,revision,authorization,helpers,events,launch_count,attempt_count,token_usage:null,cost:null,error,redacted:false}`。隐私关闭后的安全控制响应返回`redacted:true`及脱敏状态，客户端必须清理所有敏感缓存并拒绝在途旧快照，不能把200当作恢复访问。

Helper：`{id,profile,goal,scope,constraints,context,allowed_actions,expected_return,assignment_reason,status,session_id,run_id,attempts,output,error,reported_model,model_source,work,approval,question,delivery,created_at,updated_at}`。

Attempt：`{id,run_id,session_id,requested_options,effective_options,status,started_at,ended_at,output,error,reported_model,model_source,work,baseline_id,snapshot_id,changes,verification,unverified}`。所选参数、实际发送参数和CLI报告分开；未知token/费用为null；CLI结束不等于验收通过。changes使用既有版本diff结构。

状态包括 `queued_until_parent_idle / starting / running / waiting_approval / waiting_question / completed / failed / stopping / stopped / stop_unconfirmed / needs_reconcile`。delivery包括 `tool_result / awaiting_tool / next_turn / stopped / unknown_after_restart`。next_turn说明当前轮次已结束或不能安全注入，结果在原会话活动中显示并在该原生会话下一轮交接；不另开主会话冒充继续。

`POST /api/collaborations/{id}/actions` 所有动作提供非空UUID `operation_id`，异负载冲突：
- `{action:"stop"}` 取消全部帮手并撤销继续派工。
- `{action:"stop_helper",helper_id}` 停指定帮手。
- `{action:"approve",helper_id,approval_id,allow:false}` 或 `option_id`，只允许一次审批；模型工具不能代批。
- `{action:"answer",helper_id,question_id,answers:{...}}` 回答问题，原生审批不能混入答案。
- `{action:"reconcile",text}` 只记录人工核对，不自动重复派工。

停止保留文件与历史，区分请求/确认/未确认；重启非终态needs_reconcile，不重放未知命令。网络离线不自动取消，撤权必须清三端缓存并拒绝迟到快照；远程读取受文件/Git隐私控制，停止和拒绝仍可执行。

## 调用方工具

当前Claude Code与Codex均经本次启动的MCP stdio桥接调用真实宿主；不写全局CLI配置。Codex 0.169.0 dynamicTools持久化且恢复时不能更新/移除，故生产路径不注册该工具，统一使用临时MCP支持已有会话。Antigravity调用方未支持，明确返回限制，不宣传为支持。工具名：`naro_start_helper / naro_message_helper / naro_wait_helper / naro_helper_status / naro_stop_helper`。每项变更使用operation_id；启动另有 `work_key` 防止不同操作ID重复逻辑工作。启动材料明确goal/scope/constraints/context/allowed_actions/expected_return/assignment_reason/profile_id。不复制整段主会话。

Codex临时MCP仅在用户授权存在时列出exact-five enabled_tools，并逐工具设置approval_mode=approve，表示允许调用受宿主约束的这五项Naro操作，不更改原生approvalPolicy、Shell/文件/网络权限或其他MCP。帮手自己的原生审批不受此设置授权。原生MCP审批现代elicitation标签和旧`mcp_tool_call_approval_`前缀均作为用户单次审批，不能混入普通问题让模型代答。

`naro_message_helper` 支持 `{operation_id,helper_id,text,question_id?,answers?}`；带问题ID时只能回答当前非敏感原生问题，answers为问题ID→字符串数组。产品决策/额外授权须交用户，审批不能由该工具回答。

只读帮手使用现有真实materials隔离，不能仅靠plan/提示词。调用方需提供必要材料。写帮手在主轮次安全结束后取得工作区独占租约才启动，写入期间阻止普通会话/其他团队进入，不允许两个进程并发改同工作区。当前智能体并非永久只读统筹。只读结果可通过等待工具回到本轮；写结果在原会话下一轮安全交接。此限制须如实显示。

## 三端主路径

桌面/Web/iOS均在普通对话提供「智能团队：允许使用帮手」入口和精简授权；不另建团队主会话、不复制需求。普通发送无需启用。协作活动附在当前会话，可展开引擎/选项/原因/会话/公开工作/结果/审批/问题/证据。不显示旧团队入口，不请求旧接口，不读取或迁移旧团队记录；代码清理不删除用户磁盘上的历史数据。成员会话从普通侧栏去重。iOS优先结果和待处理事项，配置折叠。
