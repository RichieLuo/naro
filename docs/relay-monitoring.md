# Naro 中继监控

| 检查 | 覆盖范围 |
| --- | --- |
| 从另一台主机请求 `https://<relay>/healthz` | DNS、TLS、反代和中继进程。期望 HTTP 200 与 `{"status":"ok"}`。 |
| Prometheus 抓取 `/metrics` | 中继看到的 WebSocket 数量和断开原因、发送结果、上传和转发各阶段耗时。 |
| 使用测试账号与已配对的测试电脑探测 `/api/activity` | 账号鉴权、中继、目标电脑的 WebSocket 和桌面 HTTP API。 |

## 抓取指标

在原有环境变量的基础上，原生部署增加 `NARO_METRICS_ADDR=127.0.0.1:7320`，重启中继后从同一台主机核验。地址留空时关闭指标监听。

```sh
curl --fail --silent --show-error http://127.0.0.1:7320/metrics
curl --fail --silent --show-error https://naro.example.com/healthz
```

Docker 部署时，给现有 `relay` 服务增加以下设置。容器内监听与宿主机端口映射都需要配置。非回环监听要求设置 `NARO_METRICS_TOKEN`。将令牌放入部署环境的秘密配置，同时交给采集端读取，公开的 Nginx 站点只代理中继的业务端口。

```yaml
services:
  relay:
    environment:
      NARO_METRICS_ADDR: 0.0.0.0:7320
      NARO_METRICS_TOKEN: ${NARO_METRICS_TOKEN:?set NARO_METRICS_TOKEN}
    ports:
      - "127.0.0.1:7320:7320"
```

同机 Prometheus 配置如下。设置指标令牌时增加 `authorization.credentials_file`，文件内容为令牌，权限仅限采集进程读取。容器化 Prometheus 使用能访问指标监听地址的私有网络。

```yaml
rule_files:
  - naro-relay-alerts.yml
scrape_configs:
  - job_name: naro-relay
    scrape_interval: 30s
    static_configs:
      - targets: ["127.0.0.1:7320"]
    # authorization:
    #   credentials_file: /etc/prometheus/naro-metrics.token
```

- `naro_relay_up` 表示指标端点可以响应。Prometheus 的 `up` 反映实际抓取是否成功。
- `naro_relay_desktop_websockets` 统计当前连接的电脑。电脑关机时该数值会正常下降。
- `naro_relay_desktop_sends_total{operation,outcome}` 统计新发送（`run_start`）和续发（`run_message`）。`upload_timeout` 和 `upload_error` 出现在读取上传正文时。`dispatch_timeout` 发生在中继转发期间，`response_timeout` 发生在等待电脑响应期间。`desktop_error` 来自电脑 API。
- `naro_relay_request_duration_seconds{phase}` 为直方图。`upload` 是读取请求体，`dispatch` 是向桌面 WebSocket 队列转发，`response` 是等待响应头或流式响应开始。
- `naro_relay_websocket_disconnects_total{reason}` 按原因计数。新版桌面可报告 `peer_heartbeat_timeout` 等原因。

## Nginx 请求耗时

把 `map` 和 `log_format` 放在 Nginx 的 `http` 块中。日志使用固定路由名称和随机请求 ID，避免记录完整路径、来源 IP、Cookie、授权头和请求正文。

```nginx
map $uri $naro_route {
    default other;
    /healthz health;
    /api/account device_list;
    "~^/relay/devices/[a-f0-9]{32}/ws$" desktop_websocket;
    "~^/devices/[a-f0-9]{32}/api/access$" device_access;
    "~^/devices/[a-f0-9]{32}/api/activity$" device_activity;
    "~^/devices/[a-f0-9]{32}/api/runs$" runs;
    "~^/devices/[a-f0-9]{32}/api/runs/[^/]+/messages$" run_messages;
    "~^/devices/[a-f0-9]{32}/api/runs/[^/]+/events$" run_events;
}

log_format naro_timing escape=json
    '{"time":"$time_iso8601","edge_id":"$request_id","route":"$naro_route",'
    '"method":"$request_method","status":$status,"upstream_status":"$upstream_status",'
    '"request_seconds":$request_time,"upstream_connect_seconds":"$upstream_connect_time",'
    '"upstream_header_seconds":"$upstream_header_time",'
    '"upstream_response_seconds":"$upstream_response_time","request_bytes":$request_length}';
```

在 Naro 的 HTTPS `server` 块增加访问日志，在该站点的两个代理 `location`（桌面 WebSocket 和普通 HTTP）都设置请求头。中继在 `NARO_TRUST_PROXY=true` 时接收请求 ID。直接面向客户端的 Nginx 应覆盖客户端提供的请求 ID 和 `X-Forwarded-For`。沿用站点已有的日志轮转规则，改动后先执行 `nginx -t`。

```nginx
# HTTPS server
access_log /var/log/nginx/naro_timing.log naro_timing;

# Each proxy location
proxy_set_header X-Naro-Edge-ID $request_id;
proxy_set_header X-Forwarded-For $remote_addr;
```

`edge_id` 可关联同一条中继诊断日志。`request_seconds` 覆盖完整的 HTTP 请求，`request_bytes` 包含请求行、头和正文的总字节数。多个上游尝试可能产生一组耗时值。WebSocket 访问日志在连接关闭时写入，该行耗时是连接存续时间。 [Nginx 访问日志变量](https://nginx.org/en/docs/http/ngx_http_log_module.html) · [Nginx 上游耗时变量](https://nginx.org/en/docs/http/ngx_http_upstream_module.html#variables)

从中继部署目录读取最近的诊断日志。

```sh
docker compose logs --since 10m relay | rg 'relay_request|relay_websocket_closed'
```

用 `edge_id` 把 Nginx 日志和 `relay_request` 对上，再用 `ws_session` 找该连接的 `relay_websocket_closed` 记录。Nginx 的 `status` 是客户端收到的状态，中继的 `status` 是准备返回的状态。两者在上游提前关闭时可能不同。中继会记录收到的正文大小，以及上传、转发和等待电脑响应的各段耗时。

## 告警规则

将示例保存为 `naro-relay-alerts.yml`，使用 `promtool check rules naro-relay-alerts.yml` 校验。Prometheus 会将已触发的告警交给部署配置中的 Alertmanager，规则文件本身不负责投递。阈值按实例正常流量调整。 [Prometheus 告警规则](https://prometheus.io/docs/prometheus/latest/configuration/alerting_rules/)

同时对 Nginx 日志配置发送告警。按中继实例统计 `method=POST`、`route=runs` 或 `run_messages`、`status=502` 或 `504` 的记录，10 分钟内达到 3 次时告警。该规则也覆盖 Go 中继提前关闭、Nginx 自行返回 502 的情况。

```yaml
groups:
  - name: naro-relay
    rules:
      - alert: NaroRelayMetricsUnavailable
        expr: up{job="naro-relay"} == 0
        for: 2m
        labels:
          severity: critical
        annotations:
          summary: "Naro 中继指标抓取失败"

      - alert: NaroRelaySendFailures
        expr: |
          sum by (job, instance) (
            increase(naro_relay_desktop_sends_total{
              job="naro-relay", outcome=~"upload_timeout|upload_error|dispatch_timeout|response_timeout|transport_error"
            }[10m])
          ) >= 3
        labels:
          severity: warning
        annotations:
          summary: "Naro 中继 10 分钟内反复转发失败"

      - alert: NaroRelayWebSocketInstability
        expr: |
          sum by (job, instance) (
            increase(naro_relay_websocket_disconnects_total{
              job="naro-relay", reason=~"read_timeout|write_timeout|read_error|write_error|peer_heartbeat_timeout|peer_read_idle_timeout"
            }[10m])
          ) >= 3
        labels:
          severity: warning
        annotations:
          summary: "Naro 电脑 WebSocket 反复异常断开"
```

查看最近的 p95 阶段耗时，按 `instance` 和 `phase` 比较。 [Prometheus 直方图查询](https://prometheus.io/docs/prometheus/latest/querying/functions/#histogram_quantile)

```promql
histogram_quantile(0.95, sum by (instance, phase, le) (
  rate(naro_relay_request_duration_seconds_bucket{job="naro-relay"}[10m])
))
```

## 配对链路探测

用独立测试账号绑定一台允许持续在线的测试电脑，完成测试客户端配对。将该账号会话令牌和该客户端的 `naro_device_v2` Cookie 值放入仅探测进程可读的 `0600` 文件，凭证过期后重新签发。切勿把个人会话或配对凭证放入脚本、命令行或日志。

```json
{
  "origin": "https://naro.example.com",
  "device_id": "<测试电脑的 32 位十六进制设备 ID>",
  "session_token": "<测试账号会话令牌>",
  "device_cookie": "<已配对客户端的 naro_device_v2 Cookie 值>"
}
```

```sh
python3 relay/monitoring/probe.py /etc/naro/monitor-probe.json
```

将探测放到另一台主机，每分钟运行一次，连续失败 3 次时告警。脚本依次发出 GET 请求检查公网健康、配对与在线状态，再读取电脑活动 API，并以退出码标记结果。结果只代表这台测试电脑经该中继的链路。若要复测带附件的转发，用隔离的测试设备和生成的附件运行[现有端到端测试](../tests/e2e.mjs)，避免触发真实会话。
