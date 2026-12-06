# powerlevel11k (p11k)

[English](README.md) · [![All Contributors](https://img.shields.io/github/all-contributors/Qaaxaap/powerlevel11k?color=ee8449&style=flat-square)](#贡献者) · [![CI](https://github.com/Qaaxaap/powerlevel11k/actions/workflows/ci.yml/badge.svg)](https://github.com/Qaaxaap/powerlevel11k/actions/workflows/ci.yml) · [![LGPL-3.0-or-later](https://img.shields.io/badge/license-LGPL--3.0--or--later-blue)](COPYING.LESSER)

用 Rust 重写的 powerlevel10k 提示符引擎。

## 分支声明

该分支为重构分支，目的是重构早期过度依赖 vibe coding 导致的结构性问题，在重构完毕后会合并至 main。该分支保持[![Vibe-Scale 1.0(V2|U0|T0): Significant AI, fully reviewed](https://img.shields.io/badge/Vibe--Scale%201.0(V2%7CU0%7CT0)-Significant%20AI%2C%20fully%20reviewed-1f77b4)](https://github.com/vibesdk/vibe-scale/blob/main/scale/vibe-1.md#v2-u0-t0-score-10--significant-ai-fully-reviewed)。

由于我的英语水平问题以及维护难度的考量 我将会定期同步文档而非始终保持中英文文档同步。

因为迭代速度的缘故，暂时不保证该分支的 README 可用。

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
