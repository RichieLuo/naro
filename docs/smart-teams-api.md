# Naro 智能团队宿主 API

智能团队是普通会话内按需调用本机 CLI 帮手的新功能，不提供旧团队 API、模板、任务图、固定角色或迁移层。

## 正常会话

- `POST /api/runs`：现有普通会话字段保持不变，按需追加 `collaboration` 授权。
- 原生会话恢复使用原有 `session_id`，不另建团队主会话。
- `GET /api/models/{provider}?settings=true`：实际 CLI 模型、思考强度、速度及原生权限目录。

## 协作

- `GET /api/collaboration-capabilities`：实际调用方/帮手能力及预算边界。
- `GET /api/helper-options-capabilities`：`{permission_modes,permission_errors,materials_only,engines}`。权限项包含 `provider,id,label,description,compatible,reason`；`compatible` 表示当前原生权限语义支持，不是旧版本数据兼容。
- `GET /api/helper-profiles`：可选配置偏好列表。
- `POST /api/helper-profiles`：`{operation_id,profile}` 保存偏好，不授权、不派工。
- `GET /api/collaborations`：宿主权威记录，可按 `run_id` 或 `provider`+`session_id` 过滤。
- `POST /api/collaborations/{id}/actions`：停止、单次审批、问题答案、人工核对，均绑定 UUID operation_id。
- `POST /api/local/collaboration-tools`：本机 CLI 的受控调用通道，仅允许本轮 capability；浏览器 Cookie 不构成工具授权，远程桥不能进入。

精确字段与工具形状见[普通会话帮手契约](smart-teams-conversation-contract.md)。

## 约束

- 没有授权不挂载Naro MCP、不启动额外CLI；保存偏好不构成授权。
- 模型提出子任务，宿主校验配置、预算、权限、取消、工作区与幂等。
- 撤权后清缓存、拒绝迟到快照；安全停止/拒绝响应可为`redacted:true`，不恢复内容访问。
- 重启未知在途工作需人工核对，不自动重派。
- 不提供 `/api/teams`、`/api/team-templates` 或旧能力别名；不存在迁移/读取/写入旧团队数据库的入口。
