# Naro 帮手运行设置

这是普通会话帮手的配置，不是团队成员职位或旧模板兼容层。用户可以不填名称、用途或具体模型，直接使用CLI默认；保存配置不授权。

## Profile

```json
{"id":"可选稳定标识","name":"可选名称","purpose":"可选用途","provider":"claude","model":null,"reasoning_effort":null,"fast_mode":null,"permission_mode":null,"read_only":true}
```

- `model`、`reasoning_effort`、`fast_mode` 的具体选项来自 `/api/models/{provider}?settings=true`。null表示不覆盖CLI默认，不伪造实际采用值。
- 显式快速设置仅在该模型实际支持时接受；不支持时false也不能静默忽略。
- 原生权限语义来自 `/api/helper-options-capabilities.permission_modes`：实际目录每项均附是否支持及原因。未知、绕过、代理自动审批、不可核对custom和plan伪只读均拒绝。
- `read_only:true`要求 `permission_mode:null`，每次启动实际工具关闭与宿主沙箱，不靠文字限制。无法保证的引擎拒绝该任务，不禁用普通会话。
- `read_only:false`时permission_mode明确采用已选原生模式；null使用有界原生单次审批默认，不继承普通会话bypass。
- 用户切换引擎清空跨引擎不可复用设置；切换模型对失效值明确提示。保存的失效配置不自动修复或降权/扩权后偷偷发送。

## 授权与实际执行

- `/api/helper-profiles`只保存/读取可选偏好；载入后仍需用户确认本轮或当前原生会话授权。
- 普通会话默认、授权Profile、每次requested_options/effective_options、reported_model/model_source分别保存。
- requested是明确选择；effective是实际发送给CLI的参数，不等于CLI已确认；模型实际回报无来源则未知。
- 材料轮只收紧权限，不丢模型、思考和速度设置。写帮手等待主轮次结束再取得工作区租约。
- 无角色、能力清单、策略或任务图字段，没有旧模板迁移、旧成员映射或历史配置fallback。

工具、API及验证入口见[会话协作契约](smart-teams-conversation-contract.md)与[当前验收](smart-teams-conversation-acceptance.md)。
