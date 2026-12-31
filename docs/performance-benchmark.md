# 截图性能验收

## 目的

截图性能必须绑定到合成器、provider、版本、分辨率、帧数和内存证据。一次成功截图不能代表连续采样性能，也不能把 Portal 控制面 mock 结果写成 PipeWire 原始帧结果。

## 默认入口

```bash
scripts/benchmark-capture.sh \
  --compositor weston \
  --provider pipewire \
  --frames 60 \
  --timeout-ms 2000
```

入口会创建私有 Wayland socket、私有 D-Bus session、私有 XDG 目录和独立合成器进程组。默认关闭桌面 D-Bus mock，因为 mock 不提供真实 PipeWire graph。真实 Portal backend 无法在隔离 D-Bus 中启动时，结果必须记录为 `BLOCKED`。

可比较兼容基线。

```bash
scripts/benchmark-capture.sh --compositor niri --provider grim --frames 60
scripts/benchmark-capture.sh --compositor niri --provider nuxshot --frames 60
```

`pipewire` 运行 `nuxshot screencast-benchmark`，在一个 Portal ScreenCast session 中重复采样，并输出 `frames_captured`、`buffers_dequeued`、`bytes_copied`、P50、P95 和峰值 RSS。`grim` 记录 PNG 返回路径的耗时和压缩字节数。`nuxshot` 记录业务 provider 路由的端到端耗时。

每个采样都有单帧超时，整个 benchmark 还有独立总超时。超时会先回收该采样的进程组，打印保存的 Portal、PipeWire 和 compositor 日志，再以 `BLOCKED` 结果结束 profile，避免性能任务无限等待且丢失阶段诊断。可以用 `--hard-timeout-ms` 调整总时限。

PipeWire raw-frame conversion 使用共享 RGBA buffer pool。混合 DPI 合成使用整数 nearest-neighbor 索引，避免在每个输出像素上执行浮点坐标换算。性能报告中的 `bytes_copied` 仍然表示从源平面到最终 RGBA 帧的实际复制字节数，不能把 allocation reuse 当作零复制。`allocations` 和 RSS 需要由 runner 的 allocator/RSS 采样补充，避免只依据应用内部计数推断性能门槛。

当前代码级验收还包括 `PixelBuffer` drop 后自动归还 allocation 的单元测试，以及持续 PipeWire stream 使用共享 pool 的编译验证。它们属于 `contract-verified`，不替代真实 Portal ScreenCast 长截图的 P50/P95 和 RSS 证据。

## 输出字段

```json
{
  "provider": "portal-pipewire",
  "frames_requested": 60,
  "samples": 60,
  "streams_per_sample": 1,
  "average_ms": 0.0,
  "p50_ms": 0.0,
  "p95_ms": 0.0,
  "peak_rss_kib": 0,
  "cpu_count": 16,
  "load_average_1m": 0.0,
  "load_per_cpu": 0.0,
  "contention_warning": false,
  "health": {
    "frames_captured": 0,
    "buffers_dequeued": 0,
    "bytes_copied": 0
  }
}
```

## 验收规则

每一份结果必须同时记录以下内容。

- `scripts/record-acceptance-environment.sh` 生成的 manifest
- Git commit 和工作树状态
- 合成器版本和 profile
- 输出宽高和 scale
- provider 选择与 fallback chain
- 采样次数和采样间隔
- average、P50、P95、峰值 RSS
- PipeWire frame、dequeue、copy 计数
- CPU 数量、1 分钟 load average、每 CPU load 和 contention warning
- 是否经过 PNG 编解码
- 原始日志和失败原因

在没有真实 Portal remote、真实 PipeWire graph 或真实 compositor session 时，只能记录 `contract-verified`、`isolated-verified` 或 `BLOCKED`。性能门槛由目标平台基线决定，当前阶段先保证测量链完整，再为每个 compositor 建立可比较的门槛。

当 `contention_warning=true` 或每 CPU load 大于 1 时，结果只能作为诊断数据，不能作为性能门槛证据。宿主有受保护的高负载服务时，脚本只记录负载并把结果标为污染，不能停止、重启或修改该服务。

## 资源清理

脚本创建的合成器、fixture、D-Bus、Wayland socket 和临时文件必须在成功、失败、超时或中断时清理。它不会停止、重启或修改宿主 Magpie 服务，也不会清理任务以外的目录。
