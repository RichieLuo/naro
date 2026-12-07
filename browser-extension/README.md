# Naro 浏览器桥接

在自有系统的测试账号中登录后，Naro 可以通过 Chrome 或 Edge 扩展检查页面并发起下单测试。扩展使用当前浏览器的顶层文档和原有登录状态。Naro 不需要浏览器驱动或额外的浏览器安装。

## 加载与配对

1. 运行包含本功能的 Naro 桌面端。在 Chrome 打开 `chrome://extensions`，或在 Edge 打开 `edge://extensions`。启用开发者模式，选择「加载已解压的扩展程序」，选中本目录。扩展 ID 为 `fjgbiifcfbeaggdcjnheekfneipdcnia`。
2. 在同一浏览器完成 Naro 本机网页的常规配对，然后打开[本机桥接管理页](http://127.0.0.1:4318/api/local/browser)。端口有变更时使用桌面端显示的端口。填写测试系统的精确来源，例如 `https://orders.example.com` 或 `http://localhost:8080`，点击生成票据。协议、主机和端口均须匹配。每次生成票据会撤销之前的授权。
3. 在已登录的测试标签页点击扩展图标。在打开的独立窗口核对站点，输入 Naro 的端口和票据。票据仅可使用一次，120 秒有效。页面已标记测试控件时可直接配对。已有稳定 HTML ID 的页面也可在授权时逐个填写要开放的 ID，可选填本次使用的测试值，例如 `quantity=3`。
4. 保留扩展窗口，让测试标签页保持在原浏览器窗口中选中且可见。在 Naro 桌面端或另一个窗口里的本机工作台开始普通会话。例如发送「读取测试页摘要，填写 quantity，申请点击 submit-order，等 order-ready 可见」。如果 CLI 请求权限，在 Naro 内处理。每次填写或点击还须在扩展窗口核对站点、选择器和操作，并确认一次。未预设的测试值可在确认时填写。
5. 扩展窗口显示当前允许的来源。在管理页刷新可核对连接状态。点击任一侧的撤销按钮、关闭扩展窗口，或切换测试标签页即可结束授权。断开后重新生成票据并配对。

## 给测试页开放元素

以下标记可以加在自有系统现有的控件上。测试标识须唯一，以字母开头，最多 64 个字符，仅可使用字母、数字、连字符和下划线。

```html
<form data-naro-test="order">
  <input type="number" autocomplete="off" data-naro-test="quantity">
  <button type="submit" data-naro-test="submit-order" data-naro-public>提交测试订单</button>
</form>
<p data-naro-test="order-ready" data-naro-public>测试订单已创建</p>
```

- 摘要包含当前视口内可见、中心点未被遮挡的已开放元素，最多 32 项。表单和字段只提供类型与选择器。带有 `data-naro-public` 的叶子按钮、段落、标签、span 和 output 可提供最多 120 个字符的公开文本。用户手动开放的 ID 对相同类型的叶子元素也授权公开文本。请只开放可以发给模型的测试文本，避免凭据、个人信息及回显输入值的节点。
- 写入仅支持可用、可编辑、显式设置 `autocomplete="off"` 的 text/number 输入框。值只存在于扩展窗口和目标页面。点击仅支持原生 button。页面可以按其业务逻辑响应 DOM 的 click、input 和 change 事件。需要受信任的原生输入事件才会工作的网页控件暂不支持。
- 工具覆盖 `naro_browser_status`、`summary`、`read`、`fill`、`click`、`wait`（后五项均使用 `naro_browser_` 前缀）。先取状态和单次调用凭据，再调用一个操作。wait 最多等待 10 秒，条件为指定元素可见且可用。选择器歧义、禁用、遮挡、导航或审批期间的 DOM 变更会中断操作。iframe、shadow tree 和其他标签页均不在访问范围内。
- 同时仅允许一个来源、一个文档和一个普通本机任务轮次。配对后发起任务，使用直接执行模式。远程发起的任务、分解路由子任务、Worker、仅材料任务和显式只读或计划模式不接入桥接。Codex、Claude Code 和 Antigravity 沿用各自的 MCP 和审批通道。
- 每次点击都需要用户确认。收到已执行表示页面收到操作，订单是否创建应通过业务页面确认。请求超过 40 秒、心跳中断或服务重启会使授权或请求失效。如果提交之后丢失回执，先人工核实订单状态。桥接不会重发。
- 扩展权限为 `activeTab`、`scripting` 和本机 `http://127.0.0.1/*`。仅向选定端口的固定桥接路径发起请求。无 Cookie、密码、浏览历史或存储权限。配对和请求状态只存在内存中，桥接不写页面日志。授权公开的工具返回文本会交给所选 CLI，其会话历史按原有配置保存。

## 验证

在仓库根目录运行：

```sh
cargo test --manifest-path desktop/Cargo.toml --locked
cargo build --manifest-path desktop/Cargo.toml --locked
node tests/browser-bridge-service.mjs desktop/target/debug/narolink
node --test tests/browser-extension.mjs
```

浏览器测试使用 Playwright 和独立的临时配置，不接触日常浏览器数据。可用 `PLAYWRIGHT_MODULE` 指定已安装的 Playwright 模块入口，用 `CHROME_FOR_TESTING` 指定允许命令行加载扩展的 Chrome for Testing 可执行文件。浏览器和 Playwright 均为外部测试工具。
