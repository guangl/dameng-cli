# log-levels 命令参考

统计一个 UTF-8 达梦日志文件中带错误或警告标记的行数。每行按从左到右遇到的首个完整级别标记归类，忽略大小写。`WARN` 和 `WARNING` 都计入警告。

从本插件目录运行 `cargo build --release --locked`。下面假设程序位于 `target/release/log-levels`。

| 调用 | 输入 | 标准输出 |
| --- | --- | --- |
| `log-levels <FILE>` | 必填位置参数，指定一个可读日志文件。路径有空格时用引号括起。 | 两行统计，列之间为制表符，依次为 `ERROR` 和 `WARN`。 |
| `log-levels --help` 或 `log-levels -h` | 无额外参数。 | 用法及日志文件示例。 |
| `log-levels --dameng-plugin-info` | 无额外参数，可离线运行。 | v1 协议的 TOML 元数据，包含插件身份和用法示例。 |

```sh
printf '[ERROR] connection closed\n[WARN] retry\n[INFO] ready\n' > sample.log
target/release/log-levels sample.log
```

预期输出：

```text
ERROR	1
WARN	1
```

成功返回 0。缺少文件参数、传入多余文件参数、打开或读取日志失败时，业务命令返回非零状态，诊断写入标准错误。插件使用者运行可执行文件处理日志；登记、查看版本、更新和卸载使用 `dm`。

```sh
dm install target/release/log-levels
dm show @guangl/log-levels
```
