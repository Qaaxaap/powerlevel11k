# powerlevel11k (p11k)

[English](README.md) · [![All Contributors](https://img.shields.io/github/all-contributors/Qaaxaap/powerlevel11k?color=ee8449&style=flat-square)](#贡献者) · [![CI](https://github.com/Qaaxaap/powerlevel11k/actions/workflows/ci.yml/badge.svg)](https://github.com/Qaaxaap/powerlevel11k/actions/workflows/ci.yml) · [![LGPL-3.0-or-later](https://img.shields.io/badge/license-LGPL--3.0--or--later-blue)](COPYING.LESSER)

用 Rust 重写的 powerlevel10k 提示符引擎。

![p11k 在 zsh 中：git 状态、一次测试运行与耗时、后台任务](docs/images/demo.gif)

p11k 仍在开发中。功能已完整，开发者日常在用，但尚未定型，配置语言仍可能变动。

powerlevel10k 在 2024 年进入纯维护模式。它不再新增功能，多数 bug 不再修复，issue 无人回应，仓库也不会移交。它今天依然好用，但需要 v1.20.0 之后功能的人没有可选方案。p11k 从这里接手，保住 p10k 的外观与速度，把整条链路换成 Rust。

它不再是传统的 shell 主题。引擎接管整个终端，作为透明代理在 pty 里启动一个未加载主题的 shell。字节原样透传，引擎只在提示符出现的瞬间绘制。同一套主题因此可以用在 zsh、bash、fish 上，其它 shell 也可以，只需简单适配。

目前支持 bash、fish、zsh、pwsh。其它 shell 的适配欢迎贡献。

## 分支声明

该分支为重构分支，目的是重构早期过度依赖 vibe coding 导致的结构性问题，在重构完毕后会合并至 main。该分支保持[![Vibe-Scale 1.0(V2|U0|T0): Significant AI, fully reviewed](https://img.shields.io/badge/Vibe--Scale%201.0(V2%7CU0%7CT0)-Significant%20AI%2C%20fully%20reviewed-1f77b4)](https://github.com/vibesdk/vibe-scale/blob/main/scale/vibe-1.md#v2-u0-t0-score-10--significant-ai-fully-reviewed)。

由于我的英语水平问题以及维护难度的考量 我将会定期同步文档而非始终保持中英文文档同步。

## 快速试用

```bash
nix run github:Qaaxaap/powerlevel11k -- --shell zsh   # 不安装、不配置
```

其它安装方式见[安装](#安装)。

## 一套主题，所有 shell

头部由引擎绘制，不由 shell 绘制。同一份主题文件在 zsh、bash、fish 下给出相同的提示符。

![同一主题在 zsh、bash、fish 下的渲染](docs/images/shells.png)

## 内置主题

`--preset lean|classic|rainbow|pure` 可以不写配置就选定起点。`p11k configure` 像 p10k 的向导那样逐项询问，并写出 KDL。四者都是普通主题，任何内容都可以修改。

下图把四套配色放进同一个布局，方便对比。preset 也带布局，lean 与 pure 是单行、无边框。颜色取自 preset；preset 没有定义的段用终端默认色。

![lean、classic、rainbow、pure](docs/images/presets.png)

## 主要功能

- **多行头部**：p10k 风格，由 KDL v2 配置生成。
- **即时提示符（instant prompt）**：终端打开即显示提示符，不等待 shell 加载配置。
- **瞬态提示符（transient prompt）**：命令提交后，头部折叠为单行 `❯`。目前仅支持 zsh。
- **vi_mode / history / 宽松布局**：vi 模式指示、历史命令号与 `prompt-add-newline` 空行，随配置启用。
- **80+ 内置段**，与 p10k 的段一一对应：
  - `dir`、`vcs`、`status`、`time`、`command_execution_time`、`background_jobs`
  - 语言版本：go、rust、node、php、java、dotnet、swift
  - 云服务：aws、azure、gcloud、kube、terraform
  - 网络：ip、vpn、wifi、public_ip
  - 系统：load、ram、swap、battery、disk
  - 环境指示器：virtualenv、pyenv、rvm、nvm
- **git 状态**：仓库状态在后台线程计算，大仓库也不会阻塞提示符。
- **主题语言 KDL v2**：`layout` / `segments` / `defaults` / `separators` / `frame` / `vcs-remote-icons` / `mode` / `icon`，语法见 [docs/user/config-language.zh.md](docs/user/config-language.zh.md)。视觉不硬编码在引擎里，换配置即换主题。
- **三套图标**：`nerdfont` / `compatible` / `ascii`，按实际字体选用。locale 非 UTF-8 时自动降级为 `ascii`。顶层 `icon{}` 可按图标名逐档覆盖字符。

## 引擎原理

引擎是 pty 宿主兼透明代理。它在 pty 中启动一个未加载主题的 shell，原样转发字节，仅在提示符出现的时刻绘制。

shell 钩子宣告提示符就绪后，引擎绘制主题头部，绘制完成后交还控制。输入行仍由 shell 自己的行编辑器绘制，补全、历史与 vi 模式的几何因此保持自洽。

几何由零宽的就绪信号保证。shell 的提示符字符串在头部所需的空行之后携带 `OSC 1337;p11k;p`，引擎收到信号后把这些空行画成真实头部。输入行前缀属于 shell 的提示符字符串，行编辑器才会把用户缓冲区画在它后面。引擎不解析 pty 输出中的 ANSI 序列，也不修改用户输入。

## 终端要求

p11k 需要终端有可用的 terminfo 条目，shell 才能在原位置重绘提示符。`TERM` 为空或为 `dumb` 时按缺失处理；此时 zsh、pwsh、fish 可能把提示符行画到错误位置或丢失颜色，p11k 会打印警告。bash 在同样测试中保持自己的重绘，不警告。该检查只覆盖空与 `dumb`；`TERM` 有值但 terminfo 条目缺失的情况不会被检测。

## 安装

Nix flake：

```bash
nix profile install github:Qaaxaap/powerlevel11k
```

作为 home-manager input：

```nix
inputs.p11k.url = "github:Qaaxaap/powerlevel11k";
home.packages = [ inputs.p11k.packages.${pkgs.system}.default ];
```

Debian / Ubuntu：从 [release](https://github.com/Qaaxaap/powerlevel11k/releases) 下载 `.deb`。

```bash
sudo apt install ./p11k_<version>-1_amd64.deb
```

文件名保留版本号原样，只有 GitHub 不保留的字符会改成点号：`1.0.0-alpha.1` 的文件名是 `p11k_1.0.0-alpha.1-1_amd64.deb`，带 `+build` 的版本会显示成 `.build`。包自身的版本用 Debian 的波浪号（`1.0.0~alpha.1-1`），因此预发布版本排在同名正式版本之前。

其它发行版解压 tar 包。二进制自包含，`bin/` 可以放到任意位置。

```bash
tar xzf p11k-v1.0.0-alpha.1-x86_64-unknown-linux-gnu.tar.gz -C ~/.local
~/.local/p11k-v1.0.0-alpha.1-x86_64-unknown-linux-gnu/bin/p11k --shell zsh
```

gnu 构建需要 glibc 2.17 或更高版本，此外不需要别的运行库。musl 构建是静态的，不需要任何运行库。每个 release 还附带 `runtime-dependencies.md`，从各二进制的动态段读出，列出确切依赖。

从源码构建并安装：

```bash
cargo install --path crates/p11k-engine
```

需要 Rust 工具链。翻译在构建时编入二进制，不需要额外的翻译工具。

CI 在 x86_64 与 aarch64 Linux 上构建并测试。

## 接入 shell

若原先使用其它 shell 主题，必须先移除。p11k 不是传统 shell 主题，两者会叠加显示。

在 shell 的 rc 文件中加入一行：

```bash
# zsh
[[ -z "$P11K_ENGINE" ]] && exec /path/to/p11k --shell zsh
# bash
[[ -z "$P11K_ENGINE" ]] && exec /path/to/p11k --shell bash
# fish
if not set -q P11K_ENGINE; exec /path/to/p11k --shell fish; end
```

PowerShell 写入 `$PROFILE`：

```powershell
if (-not $env:P11K_ENGINE) { & '/path/to/p11k' --shell pwsh; exit }
```

`--shell` 可以省略，在主题配置里写 `shell "zsh"` 即可。两者都没有时，引擎回退到 `$SHELL`，但它可能不是你期望的 shell。

引擎以 exec 覆盖启动它的 shell，并继承其环境。内层 shell 会重新加载用户配置，主题除外。`P11K_ENGINE` 用于防止递归启动。

由于这一设计，请把启动 p11k 的命令放在 rc 文件顶部，否则会产生重复加载。

## 主题配置

主题是 KDL v2 文件，语法见 [docs/user/config-language.zh.md](docs/user/config-language.zh.md)。

引擎默认读取 `$XDG_CONFIG_HOME/p11k/p11k.kdl`。该文件不存在时，引擎使用内置的 lean 主题，`p11k configure` 向导会把配置写到那里。`--config <path>` 可指定其它文件，`--preset <name>` 可选用内置主题（lean / classic / rainbow / pure）。

`p11k reload` 让正在运行的会话重新读取主题文件，无需重开 shell：

```bash
$EDITOR ~/.config/p11k/p11k.kdl
p11k reload
```

引擎重绘头部并重启 git worker，`vcs` 相关属性同样生效。文件解析失败时，该命令返回错误，当前主题保持不变。输入行的宽度在引擎启动时固定。改变宽度的 `prompt_char` 会被忽略，引擎日志会记下这一点。颜色、布局、段、分隔符与边框立即生效。

## 界面语言

界面文案支持中文与英文，其它语言的翻译欢迎贡献。`P11K_LANG` 优先。否则由平台 locale 列表决定，顺序与 `sys-locale` 一致：`LANGUAGE` 在前，其后是 `LC_ALL`、`LC_MESSAGES`、`LANG`。列表首项是 `C`/`POSIX` 时保持英文。区域标签会回退到基础语言（如 `en_US` → `en`），词条文件不支持的语言回退英文。默认英文：

```bash
LANG=zh_CN.UTF-8 p11k --shell zsh   # 中文界面
p11k --shell zsh                    # 英文（默认）
```

`P11K_LOCALEDIR` 可指向包含 `.ftl` 文件的目录，以覆盖内嵌词条并新增语言（测试与翻译用）。通过安装包或 flake 安装时无需设置。

## 诊断

每个引擎把日志写到 `$XDG_STATE_HOME/p11k/logs/p11k-engine-<pid>.log`（默认 `~/.local/state/...`），并把该路径作为 `P11K_LOG_FILE` 传给内层 shell。保留最近 5 个会话。`P11K_LOG` 设置级别：`off`、`error`、`warn`、`info`（默认）或 `debug`。报缺陷时，在出问题的终端里运行 `tail -n 200 "$P11K_LOG_FILE"`。

## compat/p10k：替换 gitstatusd

`compat/p10k` 分支把原版 p10k 主题 vendor 进来，只替换内核。`p11k-d` 按 gitstatusd 线上协议逐字节应答，可以直接作为原版 `gitstatus.plugin.zsh` 的后端。

```bash
export GITSTATUS_DAEMON=/path/to/p11k-d
```

配置、外观、status 与 vcs 与 p10k 完全一致。

该分支不是主要开发方向，主线是 `main` 上的引擎，但仍会保证维护。

## 项目状态

已完成：

- gitstatusd 兼容内核（v1.5.5 协议）与性能核心：index 解析、`fstatat` 扫描、并行分片、untracked cache
- 占位协议：多行头部几何自洽，覆盖 zsh / bash / fish / pwsh
- 即时提示符 / 瞬态提示符、vi_mode、history、宽松布局
- `vi_mode` 块颜色跟随 `INSERT`、`NORMAL`、`VISUAL` 和 `OVERWRITE`
- 80+ 段、KDL 主题语言、三档图标与 `icon{}` 覆盖
- `p11k configure` 向导、Fluent 词条（zh-CN）、CI
- `p11k reload`；p10k 功能已对齐至扩展状态（`OK_PIPE` / `ERROR_PIPE` / `ERROR_SIGNAL`）与 `VCS_DISABLED_WORKDIR_PATTERN`
- p10k 开关：`ICON_PADDING`、`ICON_BEFORE_CONTENT`、`TRANSIENT_PROMPT` 在各档取值下与 p10k 一致，包括 `moderate`、显式逐段覆盖与 `same-dir`
- `vcs` 块颜色跟随 `CONFLICTED`、`MODIFIED`、`UNTRACKED` 和 `CLEAN`
- 发布产物：Nix flake、`.deb` 与 tar 包

未做：

- `LEGACY_ICON_SPACING` 不打算实现，它复刻的是 powerlevel9k 的布局 bug
- `DIR_MAX_LENGTH` 与 `DIR_MIN_COMMAND_COLUMNS(_PCT)` 无法实现，它们需要读取 zle 的 buffer，而引擎看不到
- macOS 支持
- daemon 与引擎的长期维护和加固

## 参与开发

构建与测试环境、提交规范、翻译流程与发布流程见 [CONTRIBUTING.zh.md](CONTRIBUTING.zh.md)。项目遵循[行为准则](CODE_OF_CONDUCT.md)，安全问题按[安全策略](SECURITY.md)上报，历史记录见 [CHANGELOG.md](CHANGELOG.md)。

## 贡献者

<!-- ALL-CONTRIBUTORS-LIST:START - Do not remove or modify this section -->
<!-- prettier-ignore-start -->
<!-- markdownlint-disable -->
<table>
  <tbody>
    <tr>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/Qaaxaap"><img src="https://avatars.githubusercontent.com/u/175310223?v=4&size=100" width="100px" height="100px" alt="Qaaxaap"/><br /><sub><b>Qaaxaap</b></sub></a><br /><a href="#code-Qaaxaap" title="Code">💻</a> <a href="#doc-Qaaxaap" title="Documentation">📖</a> <a href="#test-Qaaxaap" title="Tests">⚠️</a> <a href="#infra-Qaaxaap" title="Infrastructure (Hosting, Build-Tools, etc)">🚇</a> <a href="#translation-Qaaxaap" title="Translation">🌍</a> <a href="#review-Qaaxaap" title="Reviewed Pull Requests">👀</a></td>
      <td align="center" valign="top" width="14.28%"><a href="http://revitalize.top"><img src="https://avatars.githubusercontent.com/u/247487531?v=4&size=100" width="100px" height="100px" alt="Cwhirly"/><br /><sub><b>Cwhirly</b></sub></a><br /><a href="#code-Cwhirly" title="Code">💻</a> <a href="#doc-Cwhirly" title="Documentation">📖</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/RafaelJust"><img src="https://avatars.githubusercontent.com/u/74719647?v=4&size=100" width="100px" height="100px" alt="RafaelJust"/><br /><sub><b>RafaelJust</b></sub></a><br /><a href="#doc-RafaelJust" title="Documentation">📖</a> <a href="#bug-RafaelJust" title="Bug reports">🐛</a> <a href="#platform-RafaelJust" title="Packaging/porting to new platform">📦</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/SolarAquarion"><img src="https://avatars.githubusercontent.com/u/5307016?v=4&size=100" width="100px" height="100px" alt="Solomon Choina"/><br /><sub><b>Solomon Choina</b></sub></a><br /><a href="#code-SolarAquarion" title="Code">💻</a> <a href="#doc-SolarAquarion" title="Documentation">📖</a> <a href="#test-SolarAquarion" title="Tests">⚠️</a></td>
    </tr>
  </tbody>
</table>

<!-- markdownlint-restore -->
<!-- prettier-ignore-end -->

<!-- ALL-CONTRIBUTORS-LIST:END -->

## 许可证

LGPL-3.0-or-later。[COPYING.LESSER](COPYING.LESSER) 是许可证本身，[COPYING](COPYING) 是它所扩展的 GPL-3.0。

`compat/p10k` 分支 vendor 的 powerlevel10k 主题为 MIT，版权归 Roman Perepelitsa 及贡献者，原版权声明保留在 `compat/p10k/vendor/powerlevel10k/LICENSE`。
