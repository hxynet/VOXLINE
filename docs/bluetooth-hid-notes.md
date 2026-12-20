# VOXLINE 蓝牙 HID 连接排查笔记

这份笔记记录的是「系统显示已连接、应用显示未连接」「连上就断」「按键没反应」这几类问题
排查出来的结论。下次遇到同类现象，按顺序看这一页就够，不必重新试错。

## 1. 判断设备到底处在什么状态

依次看三样东西，基本就能定性：

| 看什么 | 命令 / 位置 | 说明 |
| --- | --- | --- |
| 蓝牙链路是否连着 | 应用日志 `hid_reconnect` 的 `connected=` 字段 | `0` = 链路没连；非 0（如 `32`）= 链路连着 |
| HID 服务节点在不在 | 设备树里有没有 `BTHENUM\{00001124-…}_VID&…_PID&…` | 没有 = Windows 还没枚举 HID 档 |
| HID 集合在不在 | `HID\{00001124-…}&Col01/Col02` | 没有集合，应用就「选不到设备」，也读不到按键 |

三种典型状态：

1. **链路没连**：设备休眠或没开机 → 按一下遥控器按键唤醒。
2. **链路连着、集合没有**（“半连接”）：Windows 的 HID 档没起来 → 重启 HID 服务节点，见第 4 节。
3. **集合开着、但没有报告**（“假连接”）：读句柄有效却永远收不到数据 → 同样是半连接，只是句柄还没失效。

## 2. 不要依赖 `GetInputReport` 做心跳

AB Shutter3 的消费者集合：`feature_len = 0`、`output_len = 0`，`GetInputReport` 也被设备拒绝。
也就是说这个集合**没有任何可用的保活通道**，靠 HID 请求维持链路是行不通的。

应用里的心跳按能力依次退让（`GetFeature` → `GetInputReport` → LED 输出报告），
只对支持的设备有效；对这只遥控器不生效是正常的，不要以为代码没跑。

## 3. 两个踩过的坑（重要）

**坑一：按“静默”重启节点会制造断线。**
曾经加过「25 秒没收到报告就重启 HID 节点」的规则。设备空闲时本来就没有报告，
于是正常空闲被误判成假连接，每 2 分钟重启一次节点 → 连接只能撑 6~16 秒。
**结论：不要按静默时长做自愈**，只按“链路连着但集合 20 秒不出现”判断。

**坑二：HidHide 会隐藏我们正在读的集合。**
隐藏之后句柄失效，读操作报 `os error 1167（设备没有连接）`。
现在：
- 连接设备时**不再自动**调用 HidHide；
- `hide_matching_instances` 会跳过 `hid_collection::open_instances()` 里的实例；
- 需要 HidHide 只能在设备页手动开启。

顺带一提：HidHide 对「系统仍收到遥控器按键」本来就无效（内核 kbdhid 那条链路不受它影响）。

## 4. 半连接怎么恢复

```
pnputil /restart-device "BTHENUM\{00001124-0000-1000-8000-00805F9B34FB}_VID&<VID>_PID&<PID>\<实例>&0&<地址>_C00000000"
```

等价于设备管理器里「禁用再启用」。需要管理员权限。

- 应用内已实现自动恢复：**链路连着但集合 20 秒不出现** → 自动重启该节点，
  普通权限失败会弹一次 UAC；两次自愈至少间隔 2 分钟。
- 桌面上还有 `VOXLINE-修复连接.bat`，右键以管理员身份运行即可手动恢复。

开机自启用的是**计划任务** `VOXLINE`（登录触发、`RunLevel=HighestAvailable`），
应用以管理员身份启动，自愈时不会弹 UAC；旧的 `HKCU\...\Run` 项已移除。

## 5. “已连接”是怎么判断的

`hid_collection::connected()` 需要满足其一：

1. 句柄开着，且最近 90 秒内真的收到过报告；
2. 蓝牙链路 `fConnected` 仍然连着。

只看句柄是错的：设备关机后句柄不会立刻失效，会一直显示“已连接”。

配对状态看的是 `BTHENUM\DEV_<地址>` 设备节点（不依赖 HID 服务节点），
否则刚重配、HID 档还没起来的设备会被误判成“未配对”。

## 6. 诊断方法

用带日志的构建代替正常 exe 运行：

```
cargo build --bin voxline-voice-diag --features voice-diagnostics
```

日志：`%TEMP%\VOXLIN\voice-diagnostics-<pid>-<stamp>.jsonl`

常用事件：

| 事件 | 含义 |
| --- | --- |
| `hid_collection_open` | 集合打开成功 |
| `hid_read_error` / `1167` | 读失败，设备掉线 |
| `hid_keepalive_channel` / `hid_keepalive_failed` | 心跳走的通道、失败原因（含 `feature_len`/`output_len`） |
| `hid_heal` / `hid_stale_heal` | 自愈是否触发、是否提权 |
| `hid_enum` / `hid_collection_waiting` | 枚举结果，用于看 `collection_not_found` |

## 7. 设备本身的局限

AB Shutter3 是低价的经典蓝牙 HID 实现，**空闲会自动断链**（指示灯闪烁 = 在等重连）。
这一条已经用「完全退出应用后仍然会断」验证过，不是应用造成的。

- 应用侧能做的只有：断线后自动重连（退避 3/6/12/20 秒）＋ 状态如实显示；
- 要真正“常连”，建议换走 HOGP 的设备（如 Chromecast Remote），这类空闲不会这样断，
  而且能在 `hidovergatt` 层拦截按键。
