# resize 时的 header 重绘

- 状态：草稿
- 日期：2026-12-18
- 更新：2026-12-18
- 类型：实现
- 相关：[协议](../protocol.md)、[header 设计](../header.md)

## 背景

**该文章包含 AI Agent 生成，经阅读和调整后采用**

窗口尺寸变化时，shell 和 p11k 都要重排 prompt。shell 根据 ack 在输入行上方预留空行，p11k 在收到 prompt 信号或刷新时补画 header。不同终端会对旧行重排、清除当前 prompt 或把行推入 scrollback，不同 shell 在 SIGWINCH 后的重画方式也不同。清理旧 header 时如果只按固定行数上移，重排后的行数对不上，就会擦到历史或在 header 上方留下空行。

早期实现用延迟和定时器避开拖拽中的中间宽度，清理时机和重排后的光标位置仍然对不上。旧 main 在 prompt 开始时发一次普通 `133;A`，再按折行行数原地擦除；在会重排的终端上会留下空行，在会清除 prompt 的终端上会擦掉 header 上方的历史。当前实现不按终端名字判断，改用协议标记和删除行。

## 结论

每次绘制 header 时在 header 顶行写 `133;A;redraw=0`，没有 header 行时写在输入行。`redraw=0` 让实现 shell-redraw 协议的终端不清除当前 prompt，而是按普通历史重排；不识别这个参数的终端本来就重排 prompt。这样所有会重排的终端都给出同一种旧 header 几何，引擎不需要知道终端是谁。标记要在每次绘制时写，因为 Ctrl-L、pwsh 的 F12 和 resize 都可能移动或抹掉旧位置。

旧实现提交命令时，引擎在把 Enter 转发给 shell 之前写 `133;C`，让终端把旧 prompt 当历史。现在 `133/633` 的 `B/C/D` 由 shell 的 prompt 与 preexec/postexec 钩子上报，`133;C` 不再由引擎从 Enter 推断；命令结果由 shell 写成 `D;status`，引擎暂不读取退出码。

resize 后立即同步 pty 尺寸，不按时间合并。绘制时用上次实际画到屏幕上的 header 和当前列宽计算旧 header 的物理行数，再用 `CSI M` 删除新 header 不覆盖的行；header 和输入行因此一起上移，历史与 header 之间不会留下空行。删除后再画新 header。

## 实现

值得注意的是，Agent 起初试图特判 kitty 来解决问题，而这显然是不合理的，这只是掩饰问题。特判终端模拟器在大部分时候或者说几乎是不应该被使用的。

关键路径在 `app.rs` 的 `paint_prompt_header`、`refresh.rs` 的 `rows_to_clear` 和 `render/paint.rs` 的 `remove_reflowed_rows`。`PromptRefresh` 保存上次绘制结果；`rows_to_clear(columns, new_header_rows)` 返回“旧 header 行数 + 旧 header 在新列宽下的折行数 - 新 header 行数”。`remove_reflowed_rows` 从输入行上移“新 header 行数 + 删除行数”，执行 `CSI M`，再下移“新 header 行数”回到输入行。`app.rs` 的 resize 分支只同步 pty；重绘由 shell 重印 prompt 后的信号触发，当前实现不使用 shell 的 `r` 通知。

`escape.rs` 定义 `PROMPT_START` 和 `OUTPUT_START`，`paint_header` 每次都写前者。`PromptRefresh::input` 在 prompt 状态读到 Enter 时返回 true，`app.rs` 据此在转发输入前写 `133;C`。shell 模板负责在尺寸变化时让 prompt 重印：zsh/bash 由行编辑器或 WINCH 触发，fish 在尺寸变化时重印上次 ack 的 prompt，pwsh 用 F12 调 `InvokePrompt`。各模板的生成号和 ack 规则见[协议](../protocol.md)，这里只记录和 resize 相关的差异。

## 边界

- 行删除要求终端在宽度变化时重排内容。`redraw=0` 只关闭实现 shell-redraw 协议的终端的清 prompt 行为，不能让不重排的终端折行；xterm 经典版、未打 reflow 补丁的 st、GNU screen 等不在支持范围内。如果某个终端清除当前 prompt 却不识别 `redraw=0`，`CSI M` 可能删到 header 上方的历史。kitty、tmux、foot、Alacritty、Konsole、xterm.js/VSCodium 已验证或已核对会重排；Ghostty、iTerm2、WezTerm、VTE 等只按源码和报告判断，未在实体终端确认。
- 终端把旧行重排进 scrollback 后，副本删不掉；当前 prompt 只有一个 header。过窄宽度会增加进入 scrollback 的旧 ruler/header 副本，可见区仍保持新 header 和输入行。
- 短终端或 header 被裁剪时，旧 ruler 可能在长高后残留；输入 buffer 折行后，旧 ruler 也可能留在上方。新 header 和输入行正确。旧 main 外层留下普通 `133;A` 时，会清除 prompt 的终端可能把外层 prompt 一起清掉；内层写 `redraw=0` 可以避免这种清除，旧 main 单独运行的问题不在当前分支修。
- 没有 header 配置或渲染失败时不会画 header，也不写 `133;A`。
- tmux 里 `TERM=xterm-kitty` 时，zsh 在 `xterm-kitty` terminfo 下重印 prompt 的方式不同，缩窄仍可能留下旧 header；fish 和 pwsh 在测试中保持单 header。
- 命令运行期间不重画旧 prompt；旧 prompt 由终端按当前宽度当历史重排，新 prompt 到来后才按新宽度画新 header。旧实现从 Enter 推断 `133;C`，zsh/bash 的 Ctrl-O、自定义 accept-line、typeahead 和多行续行会误判；现在由 shell 的 preexec/accept 钩子上报 `C`（plain bash 用 `PS0` 兜底）。
- 清行只在终端当前可见区进行；header 行数超过终端高度时，`CSI A` 会顶到屏幕顶部，删行可能落在可见区顶部，不能保证处理屏幕外的旧行。

## 验证

`nix develop --command just verify` 通过；`tests/resize.rs` 覆盖四个 shell 的宽度重绘、短终端恢复、输出保留、突发 resize 和 tmux 里 `TERM=xterm-kitty` 的 fish 缩窄，`app.rs` 和 `refresh.rs` 的单元测试覆盖删除行顺序、高度差和 Enter 推断。headless kitty、foot、Alacritty、Konsole 和 VSCodium 的缩窄由人工观察，没有自动化断言；tmux 回归只覆盖 fish，zsh/bash 在 `xterm-kitty` terminfo 下的残留仍是已知边界。

## 未决

命令起点已改由 shell 的 preexec/accept 事件上报，`B`、`D;status` 以及 VS Code/VSCodium 的 633 序列也已接入；633 还包括 `F/G` 续行、`H/I` 右侧提示、`E/P` 属性（`Prompt`、`ContinuationPrompt`、`IsWindows`、`Cwd`、`HasRichCommandDetection`）、`VSCODE_NONCE` 和 `EnvSingle*` 环境上报。VSCodium 命令装饰的真实 GUI 验证和 sticky scroll、wrapper 启动方式不在本笔记范围内。详见[协议](../protocol.md)。

## 变更记录

- 2026-12-18：初稿；整理 resize 重绘、终端重排和 shell 重画的边界。
- 2026-12-18：去掉定时器，改为 `133;A;redraw=0`、`133;C` 和 `CSI M` 删除重排行；去掉 kitty 特判。
- 2026-12-18：去臃肿化。
- 2026-12-18：接入 shell 命令事件与 OSC 133/633 后端；补 `F/G`、`H/I`、`E/P` 属性、`VSCODE_NONCE` 和 `EnvSingle*` 环境上报。
- 2026-12-18：plain bash 在 `DEBUG` 空闲时用 DEBUG trap 上报 `E/C/c` 并声明 rich；在无头 VSCodium 1.143 里验证 zsh/fish/pwsh/plain bash 的装饰、zsh 真实注入路径的 nonce/环境变量、右侧提示和多行命令；用户 `DEBUG` trap（初始化时可见）或 bash-preexec（`bash_preexec_imported`）存在时保留 `PS0` 回退。
- 2026-12-18：直接以 p11k 作为 VSCodium 终端 profile 实测：VSCodium 仍下发 `VSCODE_NONCE` 与 `TERM_PROGRAM=vscode`，p11k 回显令牌后装饰、rich hover 和重跑命令都正常；`VSCODE_SHELL_ENV_REPORTING` 只在注入路径出现，直接 profile 不上报环境。
- 2026-12-19：命令导航（Ctrl+Up/Down、Scroll to Previous/Next Command）没有专用 OSC，使用 `A/B/E/C/D` 形成的命令检测记录（筛选带 `D` 退出码的命令）及 `F/G`、`H/I`、`P;HasRichCommandDetection` 等；在直接 p11k profile 的 VSCodium 里实测上一条/下一条命令滚动和命令引导条正常，`SetMark` 不参与。
- 2026-12-19：补 resize 期间 OSC 行为：fish 在命令运行中 resize 后原来走 redraw 分支，只剩 `B`/`H`/`I`，缺 `A` 和属性；改为命令后必走新 ack，并用 fish 4.9 的 prompt 尺寸参数检测 resize、redraw 时成对发 `A/B`。plain bash 的 `DEBUG` trap 改为按历史条目号判断当前条目，保留多行 `for/if` 的完整 `E`，`HISTIGNORE`/关闭历史不再复用旧行；加 `set -T` 让子 shell 也上报；每个 prompt 核对 `DEBUG` 所有权，运行时被用户 trap/bash-preexec/ble 接管就回退 `PS0` 并撤回 rich。`F/G` 在续行 resize 时会重复、fish 右提示 `H/I` 会重复，属于上游静态 PS2/右提示重绘行为；fish prompt-visible redraw 只补 `B`，续行 redraw 只发 `B`，后者把 command start/装饰移到续行、prompt start/导航留在首行。子 shell 复合命令用每 prompt 的原子标记目录保证 `E/C/c` 只报一次；`HISTTIMEFORMAT` 在读 history 时临时清空；plain bash 回退时发 `HasRichCommandDetection=False`，避免终端粘在“丰富”。初始 `DEBUG` trap 探测前由 `bash.rc`/`login.rc` 临时开 `functrace`，否则 bash 在 sourced 文件里看不到用户 trap，会覆盖它；回退时恢复用户原有选项。用户实测旧 `target/use/p11k` 主二进制（只有 `133;A/B`）→ 嵌套 `p11k-test` 后 VSCodium 置 rich → `exit` 回旧二进制仍“丰富”，是 VSCodium 的粘性标志；未修改主二进制。
