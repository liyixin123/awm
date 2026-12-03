# AWM 变更日志

## [Unreleased]

## [0.2.2] - 2026-12-03

- fix(gui): 隐藏 Windows 桌面端启动时的控制台 (6bbbc15)

## [0.2.1] - 2026-12-01

### 任务管理

- 统一从 `tasks/YYYY-MM-DD/<任务名>/README.md` 的 Frontmatter 读取任务及状态。旧版独立工作流记录停止扫描。
- 继续识别任务目录中的历史 `input/`、`output/` 和 `runs/*/scratch/` 文件。

### CLI 和桌面端兼容性

- CLI 移除 `--source` 参数以及 JSON 输出中的 `by_source` 字段。使用这些接口的脚本需同步调整。
- 桌面端移除任务来源筛选和 Trace 徽章。
