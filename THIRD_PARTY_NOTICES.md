# DS Studio Mobile 第三方声明 / Third-Party Notices

DS Studio Mobile 是一个 Android 音乐工作站，基于 Honeydew 0.5.6 修改而来，并包含 Lemon Studio 和 Gridline 的代码，以及 DS Studio 新增的插件。

- **整体许可**：本发行版作为整体按 **GNU GPL v3.0** 分发，见仓库根目录的 [`LICENSE.txt`](LICENSE.txt)。上游 Honeydew 和 Lemon Studio 的许多文件仍然各自标注 **GPL-3.0-or-later**；因为发行版包含只按 GPL-3.0 提供的 Gridline 代码，整个组合作品不应声称可按 GPL 的后续版本分发。
- **源代码**：`https://github.com/mmmmsqq/DS-Studio-Mobile`
- **本文件**：随源代码、APK 和官网一同提供；无法完整列在下面的许可证原文放在 [`licenses/`](licenses/) 目录。
- **商标**：见 [`TRADEMARKS.md`](TRADEMARKS.md)。GPL 许可不包含任何商标、图标或品牌使用权。

本文件下面保留上游 Honeydew 原有的全部第三方声明，并补充 DS Studio 新增的 Gridline、AAP、Kotlin 等组件以及音色库来源。

This app includes the third-party software below, each under its own license.

The Honeydew logo (`assets/branding/`) is a derivative of "Melon" by afitrose, licensed as Free for commercial use WITH
ATTRIBUTION; see [`assets/branding/README.md`](assets/branding/README.md).

## Lemon Studio `os-flp` (FL Studio project files)

- Source: Lemon Studio by ItsAlphaNeon (<https://github.com/ItsAlphaNeon/Lemon-Studio>), `crates/os-flp`.
- Copyright (C) 2026 ItsAlphaNeon.
- License: GPL-3.0-or-later, the same license as Honeydew ([`LICENSE.txt`](LICENSE.txt)).
- Modified: the FLP container and event layer (`container.rs`, `event.rs`, `check.rs`, `error.rs`) lives in `src/flp/`,
  each file keeping its copyright and SPDX header and noting the change: `thiserror` derives replaced by plain
  `Display` impls, module paths moved. Honeydew's own mapping (`src/flp/import.rs`, `src/flp/export.rs`) follows the
  layout of Lemon Studio's project writer (event order, playlist and track record templates, the audio clip
  channel's sample settings, a new channel's key zone). `src/flp/mixer.rs` ports its new-mixer writer and Fruity
  Parametric EQ 2's saved state image (from `plugins/lemon-parametric-eq-2`), keeping the copyright and SPDX header.

## rusty_mp3 1.0.0 (MP3 export)

- Source: the `rusty_mp3` 1.0.0 crate from crates.io (<https://github.com/Remade-With-Rust/remade_ffmpeg_rs>,
  `crates/rusty_mp3`).
- Copyright 2026 Mata Network.
- License: Apache License 2.0, reproduced below. The crate ships no NOTICE file.
- Modified: a copy lives in `vendor/rusty_mp3`. Its debug environment variables (`MP3_*`, `RFF_MP3_XRPOW`) are no
  longer read, its `lab` module, examples and tests are left out, and one unused-variable warning is silenced. Each
  modified file starts with `Modified from rusty_mp3 1.0.0`, and each changed place is marked `Vendored (studio)`.

```text
                                 Apache License
                           Version 2.0, January 2004
                        http://www.apache.org/licenses/

   TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION

   1. Definitions.

      "License" shall mean the terms and conditions for use, reproduction,
      and distribution as defined by Sections 1 through 9 of this document.

      "Licensor" shall mean the copyright owner or entity authorized by
      the copyright owner that is granting the License.

      "Legal Entity" shall mean the union of the acting entity and all
      other entities that control, are controlled by, or are under common
      control with that entity. For the purposes of this definition,
      "control" means (i) the power, direct or indirect, to cause the
      direction or management of such entity, whether by contract or
      otherwise, or (ii) ownership of fifty percent (50%) or more of the
      outstanding shares, or (iii) beneficial ownership of such entity.

      "You" (or "Your") shall mean an individual or Legal Entity
      exercising permissions granted by this License.

      "Source" form shall mean the preferred form for making modifications,
      including but not limited to software source code, documentation
      source, and configuration files.

      "Object" form shall mean any form resulting from mechanical
      transformation or translation of a Source form, including but
      not limited to compiled object code, generated documentation,
      and conversions to other media types.

      "Work" shall mean the work of authorship, whether in Source or
      Object form, made available under the License, as indicated by a
      copyright notice that is included in or attached to the work
      (an example is provided in the Appendix below).

      "Derivative Works" shall mean any work, whether in Source or Object
      form, that is based on (or derived from) the Work and for which the
      editorial revisions, annotations, elaborations, or other modifications
      represent, as a whole, an original work of authorship. For the purposes
      of this License, Derivative Works shall not include works that remain
      separable from, or merely link (or bind by name) to the interfaces of,
      the Work and Derivative Works thereof.

      "Contribution" shall mean any work of authorship, including
      the original version of the Work and any modifications or additions
      to that Work or Derivative Works thereof, that is intentionally
      submitted to Licensor for inclusion in the Work by the copyright owner
      or by an individual or Legal Entity authorized to submit on behalf of
      the copyright owner. For the purposes of this definition, "submitted"
      means any form of electronic, verbal, or written communication sent
      to the Licensor or its representatives, including but not limited to
      communication on electronic mailing lists, source code control systems,
      and issue tracking systems that are managed by, or on behalf of, the
      Licensor for the purpose of discussing and improving the Work, but
      excluding communication that is conspicuously marked or otherwise
      designated in writing by the copyright owner as "Not a Contribution."

      "Contributor" shall mean Licensor and any individual or Legal Entity
      on behalf of whom a Contribution has been received by Licensor and
      subsequently incorporated within the Work.

   2. Grant of Copyright License. Subject to the terms and conditions of
      this License, each Contributor hereby grants to You a perpetual,
      worldwide, non-exclusive, no-charge, royalty-free, irrevocable
      copyright license to reproduce, prepare Derivative Works of,
      publicly display, publicly perform, sublicense, and distribute the
      Work and such Derivative Works in Source or Object form.

   3. Grant of Patent License. Subject to the terms and conditions of
      this License, each Contributor hereby grants to You a perpetual,
      worldwide, non-exclusive, no-charge, royalty-free, irrevocable
      (except as stated in this section) patent license to make, have made,
      use, offer to sell, sell, import, and otherwise transfer the Work,
      where such license applies only to those patent claims licensable
      by such Contributor that are necessarily infringed by their
      Contribution(s) alone or by combination of their Contribution(s)
      with the Work to which such Contribution(s) was submitted. If You
      institute patent litigation against any entity (including a
      cross-claim or counterclaim in a lawsuit) alleging that the Work
      or a Contribution incorporated within the Work constitutes direct
      or contributory patent infringement, then any patent licenses
      granted to You under this License for that Work shall terminate
      as of the date such litigation is filed.

   4. Redistribution. You may reproduce and distribute copies of the
      Work or Derivative Works thereof in any medium, with or without
      modifications, and in Source or Object form, provided that You
      meet the following conditions:

      (a) You must give any other recipients of the Work or Derivative
          Works a copy of this License; and

      (b) You must cause any modified files to carry prominent notices
          stating that You changed the files; and

      (c) You must retain, in the Source form of any Derivative Works
          that You distribute, all copyright, patent, trademark, and
          attribution notices from the Source form of the Work,
          excluding those notices that do not pertain to any part of
          the Derivative Works; and

      (d) If the Work includes a "NOTICE" text file as part of its
          distribution, then any Derivative Works that You distribute must
          include a readable copy of the attribution notices contained
          within such NOTICE file, excluding those notices that do not
          pertain to any part of the Derivative Works, in at least one
          of the following places: within a NOTICE text file distributed
          as part of the Derivative Works; within the Source form or
          documentation, if provided along with the Derivative Works; or,
          within a display generated by the Derivative Works, if and
          wherever such third-party notices normally appear. The contents
          of the NOTICE file are for informational purposes only and do
          not modify the License. You may add Your own attribution notices
          within Derivative Works that You distribute, alongside or as an
          addendum to the NOTICE text from the Work, provided that such
          additional attribution notices cannot be construed as modifying
          the License.

      You may add Your own copyright statement to Your modifications and
      may provide additional or different license terms and conditions
      for use, reproduction, or distribution of Your modifications, or
      for any such Derivative Works as a whole, provided Your use,
      reproduction, and distribution of the Work otherwise complies with
      the conditions stated in this License.

   5. Submission of Contributions. Unless You explicitly state otherwise,
      any Contribution intentionally submitted for inclusion in the Work
      by You to the Licensor shall be under the terms and conditions of
      this License, without any additional terms or conditions.
      Notwithstanding the above, nothing herein shall supersede or modify
      the terms of any separate license agreement you may have executed
      with Licensor regarding such Contributions.

   6. Trademarks. This License does not grant permission to use the trade
      names, trademarks, service marks, or product names of the Licensor,
      except as required for reasonable and customary use in describing the
      origin of the Work and reproducing the content of the NOTICE file.

   7. Disclaimer of Warranty. Unless required by applicable law or
      agreed to in writing, Licensor provides the Work (and each
      Contributor provides its Contributions) on an "AS IS" BASIS,
      WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or
      implied, including, without limitation, any warranties or conditions
      of TITLE, NON-INFRINGEMENT, MERCHANTABILITY, or FITNESS FOR A
      PARTICULAR PURPOSE. You are solely responsible for determining the
      appropriateness of using or redistributing the Work and assume any
      risks associated with Your exercise of permissions under this License.

   8. Limitation of Liability. In no event and under no legal theory,
      whether in tort (including negligence), contract, or otherwise,
      unless required by applicable law (such as deliberate and grossly
      negligent acts) or agreed to in writing, shall any Contributor be
      liable to You for damages, including any direct, indirect, special,
      incidental, or consequential damages of any character arising as a
      result of this License or out of the use or inability to use the
      Work (including but not limited to damages for loss of goodwill,
      work stoppage, computer failure or malfunction, or any and all
      other commercial damages or losses), even if such Contributor
      has been advised of the possibility of such damages.

   9. Accepting Warranty or Additional Liability. While redistributing
      the Work or Derivative Works thereof, You may choose to offer,
      and charge a fee for, acceptance of support, warranty, indemnity,
      or other liability obligations and/or rights consistent with this
      License. However, in accepting such obligations, You may act only
      on Your own behalf and on Your sole responsibility, not on behalf
      of any other Contributor, and only if You agree to indemnify,
      defend, and hold each Contributor harmless for any liability
      incurred by, or claims asserted against, such Contributor by reason
      of your accepting any such warranty or additional liability.

   END OF TERMS AND CONDITIONS

   APPENDIX: How to apply the Apache License to your work.

      To apply the Apache License to your work, attach the following
      boilerplate notice, with the fields enclosed by brackets "[]"
      replaced with your own identifying information. (Don't include
      the brackets!)  The text should be enclosed in the appropriate
      comment syntax for the file format. We also recommend that a
      file or class name and description of purpose be included on the
      same "printed page" as the copyright notice for easier
      identification within third-party archives.

   Copyright 2026 Mata Network

   Licensed under the Apache License, Version 2.0 (the "License");
   you may not use this file except in compliance with the License.
   You may obtain a copy of the License at

       http://www.apache.org/licenses/LICENSE-2.0

   Unless required by applicable law or agreed to in writing, software
   distributed under the License is distributed on an "AS IS" BASIS,
   WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
   See the License for the specific language governing permissions and
   limitations under the License.
```

## zvidlib-vorbis-encoder 0.5.0, zvidlib-core 0.5.0, zvidlib-vorbis-syntax 0.5.0 (OGG export)

- Source: the three crates from crates.io (<https://github.com/lsegal/zvidlib>), unmodified.
- Copyright (c) 2026 Loren Segal.
- License: MIT, reproduced below (the `LICENSE` file that `zvidlib-vorbis-encoder` and `zvidlib-core` each ship;
  `zvidlib-vorbis-syntax` names the same license).

```text
MIT License

Copyright (c) 2026 Loren Segal

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## libvorbis 1.3.7 (OGG export, through zvidlib-vorbis-encoder)

- zvidlib-vorbis-encoder's Vorbis encoder is a port of the encoder in Xiph.Org libvorbis 1.3.7
  (<https://xiph.org/vorbis/>), and its tables are generated from libvorbis's own. The crate's
  `THIRD_PARTY_NOTICES.md` carries this notice:

```text
Copyright (c) 2002-2020 Xiph.org Foundation

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

- Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.

- Redistributions in binary form must reproduce the above copyright
notice, this list of conditions and the following disclaimer in the
documentation and/or other materials provided with the distribution.

- Neither the name of the Xiph.org Foundation nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
``AS IS'' AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED.  IN NO EVENT SHALL THE FOUNDATION
OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## ogg 0.8.0 (OGG export)

- Source: the `ogg` 0.8.0 crate from crates.io (<https://github.com/RustAudio/ogg>), unmodified.
- License: BSD 3-Clause, reproduced below. Its dependency `byteorder` 1.5.0 is used under the Unlicense, which asks
  for no notice.

```text
NOTE:
The full list of contributors can be obtained by looking
at the VCS log (originally, this crate was git versioned,
there you can do "git shortlog -sn" for this task).

License text
------------
Copyright (c) 2016-2017 est31 <MTest31@outlook.com> and contributors
Copyright (c) 2002-2015 Xiph.org Foundation

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

- Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.

- Redistributions in binary form must reproduce the above copyright
notice, this list of conditions and the following disclaimer in the
documentation and/or other materials provided with the distribution.

- Neither the name of the Xiph.org Foundation nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
``AS IS'' AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED.  IN NO EVENT SHALL THE FOUNDATION
OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## Lemon Studio's plugin hosts (VST3, VST2 and CLAP plugins, desktop)

- Source: Lemon Studio (<https://github.com/ItsAlphaNeon/Lemon-Studio>) at commit
  `219ed4ee8bfb534b91282e3ef45ded438292eee8`: the crates `os-host`, `os-clap`, `os-vst3` and `os-vst2`, and parts of
  `os-engine`, `os-app` and `os-flp` (the plugin search and scanner, `src/plugins/scan.rs`; the X11 editor window,
  `src/plugins/window.rs`; FL Studio's plugin wrapper state, `src/flp/wrapper.rs`).
- Copyright (C) 2026 ItsAlphaNeon.
- License: GPL-3.0-or-later, the license of Honeydew itself ([`LICENSE.txt`](LICENSE.txt)); every file keeps its copyright and
  SPDX header.
- Modified: a copy lives in `vendor/lemon-studio`, whose `README.md` lists each change from upstream (the engine types
  reduced to what the hosts use; a MIDI hook for pitch bend, channel pressure and CCs, marked
  `Honeydew (vendored addition)`). The ported app files start with a `Modified for Honeydew` line.

## Lemon Studio's reverb and limiter (Lemon Reverb and Lemon Limiter)

- Source: Lemon Studio (<https://github.com/ItsAlphaNeon/Lemon-Studio>), at the commit `vendor/lemon-studio/README.md`
  pins (`eb1c13ee6108e30bedfdb21679c60bc30535da2b` at first): `crates/os-engine/src/effects/` (the reverb, the limiter's
  dynamics and their siblings), and the knob names and value texts of `plugins/lemon-reverb` and `plugins/lemon-limiter`
  (`src/params/lemon.rs`).
- Copyright (C) 2026 ItsAlphaNeon.
- License: GPL-3.0-or-later, the license of Honeydew itself ([`LICENSE.txt`](LICENSE.txt)); every file keeps its copyright and
  SPDX header.
- Modified: none in `vendor/lemon-studio/os-engine/src/effects/`, a copy of upstream's files
  (`tools/sync-lemon-effects.sh` updates them). `src/params/lemon.rs` starts with a `Modified for Honeydew` line.

## Lemon Studio's plugins (Lemon Trio, Lemon Sampler and Lemon Parametric EQ)

- Source: Lemon Studio (<https://github.com/ItsAlphaNeon/Lemon-Studio>), at the commit `vendor/lemon-studio/README.md`
  pins (`6e9c3b9d7c7cfa5a31dc2dc087358ba04eebc96e` at first): `plugins/lemon-3x-osc`, `plugins/lemon-sampler`,
  `plugins/lemon-parametric-eq-2`, the crates they use (`os-plugkit`, `os-ui`, `os-theme`, `os-hostlink`, `os-model`,
  `os-dsp`, `os-paths`) and four files of `os-engine`. Since 0.4.9 also `plugins/lemon-small-fx` and its ten plugins
  (`plugins/lemon-soft-clipper` … `plugins/lemon-phaser`), `plugins/lemon-delay`, `plugins/lemon-vocoder`,
  `plugins/press`, `plugins/pulp-filter`, `plugins/lemon-peak-controller` and `plugins/lemon-formula-controller`.
- Also `plugins/tesla` (Tesla), from the same repository at the same commit, under the same terms.
- Also (0.4.9): `plugins/citrus` (Citrus), `plugins/lemon-drum-sampler` (Lemon Drum Sampler) and `plugins/lemon-slicer`
  (Lemon Slicer).
- Copyright (C) 2026 ItsAlphaNeon, and thacer13 for parts of `os-engine`.
- License: GPL-3.0-or-later, the license of Honeydew itself ([`LICENSE.txt`](LICENSE.txt)); every file keeps its copyright and
  SPDX header.
- Modified: a copy lives in `vendor/lemon-studio`; Honeydew's changes are `vendor/lemon-studio/honeydew.patch`, marked
  `Honeydew (vendored change)` or `(vendored addition)`, and one uniform change to each plugin's editor made by
  `tools/sync-lemon-plugins.sh` (`feature = "embed"`, `os_plugkit::park!`), all listed in that folder's `README.md` (the
  editors drawn into Honeydew's window on every platform, the browser build without threads or C++).

## nih-plug (the built-in plugins' framework)

- Source: <https://github.com/robbert-vdh/nih-plug>, commit `de421011f41a6d10fc8c7a6084e4f4dee0143683`, the core crate
  and its derive macros.
- License: ISC, reproduced below.
- Modified: a copy lives in `vendor/nih-plug` without its VST3 and standalone wrappers; in the browser build its
  background tasks run without a thread and it takes Lemon Studio's `lemon-web` editor window, and on Windows it gives
  an editor its window as an X11 window id (`vendor/nih-plug/README.md`).

```text
ISC License

Copyright (c) 2022-2024 Robbert van der Helm

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH
REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY
AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT,
INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM
LOSS OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR
OTHER TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR
PERFORMANCE OF THIS SOFTWARE.
```

## The built-in plugins' fonts and icons

Lemon Studio's plugin editors draw with these (`vendor/lemon-studio/os-ui`):

- **Barlow** (Semi Condensed Regular and SemiBold, Condensed Medium): Copyright 2017 The Barlow Project Authors
  (<https://github.com/jpt/barlow>), SIL Open Font License 1.1 (`vendor/lemon-studio/os-ui/fonts/Barlow/OFL.txt`).
- **Cuprum**: Copyright (c) 2008-2010 by Jovanny Lemonad (<http://www.jovanny.ru>), SIL Open Font License 1.1
  (`vendor/lemon-studio/os-ui/fonts/Cuprum/OFL.txt`).
- **Tabler Icons**' shapes (`os-ui/src/tabler.rs`), under this license:

```text
MIT License

Copyright (c) 2020-2024 Paweł Kuna

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Signalsmith Stretch (time stretching and pitch shifting: synced audio clips, drum pads and Lemon Sampler; desktop and phones)

- Source: the `signalsmith-stretch` 0.1.3 crate from crates.io (<https://github.com/colinmarc/signalsmith-stretch-rs>,
  Copyright 2024 Colin Marc) and the Signalsmith Stretch library it compiles (Copyright (c) 2022 Geraint Luff /
  Signalsmith Audio Ltd.), unmodified.
- License: MIT, both; the text is the clap-sys section's below, with these copyright lines.

## vst3-sys (VST3 interfaces, through Lemon Studio's VST3 host)

- Source: <https://github.com/robbert-vdh/vst3-sys>, commit `b3ff4d775940f5b476b9d1cca02a90e07e1922a2`, unmodified.
- License: GPL-3.0 ([`LICENSE.txt`](LICENSE.txt)).

## clap-sys 0.5.0 (CLAP interfaces, through Lemon Studio's CLAP host)

- Source: the `clap-sys` 0.5.0 crate from crates.io (<https://github.com/micahrj/clap-sys>), unmodified.
- License: MIT or Apache-2.0, at the user's choice; the MIT text is reproduced below.

```text
Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
```

## Lemon Studio's VST 2 interface notice

Lemon Studio's VST 2 host is a clean-room interface with no Steinberg SDK; it ships this notice
(`vendor/lemon-studio/os-vst2/LICENSE-vst2sdk.txt`):

```text
Copyright 2020 Michael Fabian 'Xaymar' Dirks <info@xaymar.com>

Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following disclaimer in the documentation and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its contributors may be used to endorse or promote products derived from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

---

# DS Studio Mobile 新增的组件

## 上游项目

### Honeydew

- 项目：Honeydew 0.5.6，<https://github.com/daijro/honeydew>
- 版权：Copyright (c) 2026 The Honeydew contributors
- 许可：GPL-3.0-or-later（本发行版按 GPL-3.0 分发，完整文本见 [`LICENSE.txt`](LICENSE.txt)）
- 修改：DS Studio Mobile 对 Honeydew 0.5.6 做了大量修改，包括新增 DS 系列插件、中文界面与翻译、Android 打包和资源调整；具体差异以源代码仓库为准。原始文件保留原有版权和许可证头。

### Lemon Studio

- 项目：Lemon Studio，<https://github.com/ItsAlphaNeon/Lemon-Studio>
- 版权：Copyright (C) 2026 ItsAlphaNeon 和 Lemon Studio 贡献者
- 许可：GPL-3.0-or-later（本发行版按 GPL-3.0 分发，完整文本见 [`LICENSE.txt`](LICENSE.txt)）
- 包含方式：Honeydew 的插件宿主、FLP 读写、Lemon Reverb、Lemon Limiter、Lemon Trio、Lemon Sampler、Lemon Parametric EQ、Citrus、Lemon Drum Sampler、Lemon Slicer、若干效果插件、控制器和 Tesla 等代码（`vendor/lemon-studio/`），以及 DS Studio 新增插件所基于的 `ds-kit` 代码。每个文件保留原版权和许可证头；修改说明见 Honeydew 的原声明和源文件头。

### Gridline

- 项目：Gridline 0.7.9，<https://github.com/lolitemaultes/Gridline>
- 版权：Gridline 贡献者（见上游仓库及各文件头）
- 许可：GPL-3.0（完整文本见 [`LICENSE.txt`](LICENSE.txt)）
- 包含方式：
  - `crates/ds-*` 中若干 DSP/界面从 Gridline 0.7.9 的 mini 包、DSP 和编辑器移植为 Rust；
  - 发行包包含 `assets/clap/ds_gridline.clap`，由 Gridline 源代码构建的 CLAP 插件套件；
  - 具体使用和修改情况以源代码仓库及文件头注释为准。
- Gridline 的第三方组件许可证见 [`licenses/gridline/`](licenses/gridline/) 和下面的原NOTICE。

#### Gridline 0.7.9 的第三方声明（原文）

以下为 Gridline 0.7.9 `third_party/NOTICE.md` 的内容。DS Studio Mobile 不一定启用了 Gridline 的全部功能或打包了全部列出的库，但完整保留该声明以避免遗漏。

```markdown
# Third-party code in Gridline

Gridline is GPL-3.0. The code below is vendored in this folder under its own licence, all
GPL-3.0-compatible; each folder holds the licence text and a VERSION.txt with the exact version,
where it comes from and whether it was changed.

| Folder | Version | Licence | Used for |
|---|---|---|---|
| `imgui/` | Dear ImGui 1.92.9 (docking) | MIT | the interface |
| `lua/` | Lua 5.4 | MIT | scripting (one patch, see README.gridline.md) |
| `rtmidi/` | RtMidi | MIT-style | MIDI devices |
| `signalsmith-stretch/`, `signalsmith-linear/` | Signalsmith Stretch / Linear | MIT | time stretching, pitch shifting |
| `rubberband/` | Rubber Band Library 4.0.0 | GPL-2.0-or-later | the Rubber Band time mode (three patches, see README.gridline.md) |
| `clap/` | CLAP headers | MIT | hosting CLAP plugins, the CLAP build |
| `vst3/` | VST 3 plug-in interfaces | MIT | hosting VST3 plugins, the VST3 build |
| `lv2/` | LV2 headers | ISC | hosting LV2 plugins |
| `dr_libs/`, `stb/stb_vorbis.c` | dr_wav / dr_flac / dr_mp3, stb_vorbis | public domain or MIT-0 / MIT | audio decoding |
| `nanosvg/` | nanosvg | zlib | interface icons |
| `stb/stb_image.h`, `stb/stb_image_write.h` | 2.30 / 1.16 | public domain or MIT | profile pictures (J-111) |
| `libjuice/` | libjuice 1.7.4 | MPL-2.0 | collaboration: ICE, STUN, TURN (J-111) |
| `libplum/` | libplum 0.6.0 | MPL-2.0 | collaboration: router port mapping (J-111) |
| `monocypher/` | Monocypher 4.0.2 | BSD-2-Clause or CC0-1.0 | collaboration: encryption, signatures (J-111) |
| `ara/` | Celemony ARA SDK 2.3.0 (ARA_API, ARA_Library, ARA_Examples' test plug-in) | Apache-2.0 | ARA 2 hosting of audio clips (K-91); the test plug-in is built for the tests only |

Apache-2.0 (the ARA SDK) is compatible with the GPL-3.0 (one-way, into GPL-3.0 works). The SDK's files are
unmodified and keep their licence headers; `ara/` holds the SDK's LICENSE.txt files and the examples'
NOTICE.txt, as the Apache License asks.

MPL-2.0 (libjuice, libplum) is compatible with the GPL-3.0 through MPL-2.0 section 3.3; neither
library carries an "Incompatible With Secondary Licenses" notice. Their source files are unmodified
(libplum's internal helper names are renamed at compile time so both link into one program, see
CMakeLists.txt); the MPL requires that the source of these files stays available, which this
repository does.

Not vendored, but credited: the layout of Serum 1 `.fxp` / VST2 chunks that Plasma reads
(`src/packs/plasma/plasma_serum_dsp.cpp`: parameter order, modulation source ids, menu orders)
follows the format notes of serum2vital (https://github.com/btesser/serum2vital, GPL-3.0).

## Mixxx (Platter's controller jog wheel)

| | |
|---|---|
| Project | Mixxx, Digital DJ'ing software: https://mixxx.org, https://github.com/mixxxdj/mixxx |
| Version | 2.4.2 (tag `2.4.2`) |
| Licence | GPL-2.0-or-later, used under the GPL-3.0 (the full text is in `LICENSE`) |
| Copyright | Copyright (C) 2001-2024 Mixxx Development Team |
| Gridline files | `src/packs/platter/platter_mixxx_scratch.h`, `src/packs/platter/platter_mixxx_scratch_dsp.cpp` |

Platter's controller jog wheel (a DDJ-200 or any MIDI wheel bound to the jog and touch controls)
scratches with code ported from Mixxx 2.4.2, modified for Gridline (one deck per object, no Qt
timers or allocation on the audio thread, state hooks for performance capture). It is derived from:

- `src/util/alphabetafilter.h` (AlphaBetaFilter, itself a C++ version of xwax's `pitch.h`,
  Copyright (C) 2010 Mark Hills)
- `src/util/rotary.h`, `src/util/rotary.cpp` (the jog control's moving average)
- `src/controllers/scripting/legacy/controllerscriptinterfacelegacy.cpp` (scratchEnable,
  scratchTick, scratchProcess, scratchDisable and the 1 ms scratch timer)
- `src/engine/controls/ratecontrol.cpp` (getJogFactor, the scratch and jog part of calculateSpeed)
- `src/engine/bufferscalers/enginebufferscalelinear.cpp` (the rate ramp across an audio buffer)
- `res/controllers/Pioneer-DDJ-200-scripts.js` (the DDJ-200 mapping's touch, scratch and jog
  handlers and their filter values)

Both files carry Mixxx's copyright and licence notice. The rest of Platter's scratching (the
mouse's scratch loop, the throw, the motor, the level curve) follows Mixxx's approach but is
Gridline's own code.

Not vendored, but included as data: the period table that tracker modules use for pitch
(`src/core/TrackerTables.cpp`, 96 values) is taken from ft2-clone
(https://github.com/8bitbubsy/ft2-clone, BSD-3-Clause, Copyright (c) 2016-2026, Olav Sørensen),
because those values cannot be rebuilt from a formula and modules only play in tune with them.
The full licence text is in that file. ft2-clone and libxmp were also used, outside Gridline, as
reference players to check that imported modules sound the same; none of their code is included.

## Programs shipped beside Gridline (Import from URL, J-192)

The release packages carry two separate programs that Gridline runs for File > Import > Import
from URL. They are not linked into Gridline and not kept in this repository: the release workflow
fetches them (`tools/release/fetch-media-tools.py`, versions and SHA-256 in
`tools/release/media-tools.json`), and Gridline installs the same files on first use where a
package has none (`docs/import-url.md`). Each package's `tools` folder holds their licence texts
(`LICENSES/`) and `SOURCES.txt` with the exact source and build settings.

| Program | Version | Licence | Source |
|---|---|---|---|
| yt-dlp | 2026.10.26 (official release binary) | Unlicense (public domain) | https://github.com/yt-dlp/yt-dlp |
| FFmpeg (`ffmpeg`, `ffprobe`) | 9.0.2, built from the unmodified source, audio only, without GPL or nonfree parts | LGPL-2.1-or-later | https://ffmpeg.org/releases/ffmpeg-9.0.2.tar.xz |

On Linux and the BSDs Gridline also runs this `ffmpeg` (or the system's) to decode M4A and AAC
samples, as a separate program; on macOS and Windows the system's own decoders (AudioToolbox,
Media Foundation) read them. No decoder library is linked or vendored for these formats.

FFmpeg is a trademark of Fabrice Bellard, originator of the FFmpeg project. Gridline is not
affiliated with the FFmpeg or yt-dlp projects.

Not vendored, but credited: Split stems (`src/engine/stems/`) runs the Hybrid Transformer Demucs
models (https://github.com/facebookresearch/demucs, code MIT, Copyright (c) Meta Platforms, Inc.
and affiliates). Gridline's implementation is its own C++ written from the published architecture
and checked against the reference output; no Demucs source is included. The trained model weights
are not part of Gridline and are never shipped with it: they are downloaded on request from their
official address (dl.fbaipublicfiles.com), and the Demucs authors provide them for research use, a
note Gridline shows before every download (docs/stems.md).
```

## Audio Plugins For Android (AAP / aap-core)

- 项目：Audio Plugins For Android (aap-core)，<https://github.com/atsushieno/aap-core>
- 版权：Copyright (c) 2019-* Audio Plugins For Android developers
- 许可：MIT（原文见 [`licenses/aap-kotlin/AAP-core-MIT.txt`](licenses/aap-kotlin/AAP-core-MIT.txt)）
- 包含方式：`libandroidaudioplugin.so`（aap-core 宿主库）、`libaapbridge.so`（DS Studio 的 C ABI 桥）以及 `classes3.dex` 中的 aap-core Kotlin 类。桥接代码（`android/aap/aap_bridge.cpp` 等）由 DS Studio 编写。

## Kotlin 标准库与 kotlinx-coroutines

- 项目：Kotlin，<https://github.com/JetBrains/kotlin>；kotlinx.coroutines，<https://github.com/Kotlin/kotlinx.coroutines>
- 版权：Copyright JetBrains s.r.o. 及各自贡献者
- 许可：Apache License 2.0（原文见 [`licenses/Apache-2.0.txt`](licenses/Apache-2.0.txt)）
- 包含方式：`classes3.dex` 中包含 Kotlin 标准库和 kotlinx-coroutines 的类，用于 AAP 插件宿主。

## 字体

- **应用图标**：改编自 “Melon” by afitrose（<https://www.freepik.com/icon/melon_5079192>），
  Free for commercial use WITH ATTRIBUTION；原始说明见 `assets/branding/README.md`。
- **Inter**：Copyright (c) 2016 The Inter Project Authors，SIL Open Font License 1.1，原文见
  [`licenses/fonts/Inter-OFL.txt`](licenses/fonts/Inter-OFL.txt)。文件名：`Inter-Regular.ttf`、`Inter-SemiBold.ttf`、`Inter-Bold.ttf`、`Inter-Italic.ttf`。
- **JetBrains Mono**：Copyright 2020 The JetBrains Mono Project Authors，SIL Open Font License 1.1，原文见
  [`licenses/fonts/JetBrainsMono-OFL.txt`](licenses/fonts/JetBrainsMono-OFL.txt)。文件名：`JetBrainsMono-Regular.ttf`、`JetBrainsMono-Bold.ttf`。
- **Open Sans**：Copyright 2020 The Open Sans Project Authors，SIL Open Font License 1.1，原文见
  [`assets/fonts/OFL.txt`](assets/fonts/OFL.txt) 和 [`licenses/fonts/OpenSans-OFL.txt`](licenses/fonts/OpenSans-OFL.txt)。
- **Droid Sans Fallback 子集（DSCJK.ttf）**：Copyright 2006–2010 Google Corp.，Apache License 2.0；由 DS Studio 从 `DroidSansFallbackFull.ttf` 提取，只保留程序用到的字符。原文见 [`licenses/Apache-2.0.txt`](licenses/Apache-2.0.txt)。
- **Lemon Studio 的插件编辑器字体**：Barlow、Cuprum（SIL OFL 1.1）和 Tabler Icons（MIT）详见上面的 Honeydew 原声明。

## 音色库与声音素材

随完整 APK 分发的音色库来自下列来源。CC0 素材无需署名，但仍在此列出；其中 **Greg Sullivan’s E-Pianos 采用 CC BY 3.0**，必须保留作者署名和许可证链接。MIT、公有领域声明和 University of Iowa 素材按其各自要求保留声明。应用内 `SETTINGS → Sound credits` 也应保留完整列表。

| Source | Author | Licence |
|---|---|---|
| [Adventure Kid Waveforms (AKWF-FREE)](https://github.com/KristofferKarlAxelEkstrand/AKWF-FREE) | Kristoffer Ekstrand (Adventure Kid) | CC0 |
| [Greg Sullivan’s E-Pianos](https://github.com/sfzinstruments/GregSullivan.E-Pianos) | Greg Sullivan; SFZ mapping by kinwie | [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/) |
| [FreePats Church Organ Emulation](https://freepats.zenvoid.org/Organ/pipe-organ.html) | Roberto (FreePats) | CC0 |
| [FreePats Concert Harp](https://freepats.zenvoid.org/OrchestralStrings/harp.html) | Versilian Studios samples, assembled by Roberto (FreePats) | CC0 |
| [FreePats Electric Organ Emulations](https://freepats.zenvoid.org/Organ/electric-organ.html) | Roberto (FreePats); Strix SoundFont Team (percussive, rock) | CC0 |
| [FreePats FM Pianos](https://freepats.zenvoid.org/ElectricPiano/synthesized-piano.html) | FreePats project and contributors | CC0 |
| [FreePats FSBS Clean Guitars](https://freepats.zenvoid.org/ElectricGuitar/clean-electric-guitar.html) | FreePats project and contributors | CC0 |
| [FreePats Old Piano FB](https://freepats.zenvoid.org/Piano/honky-tonk-piano.html) | FreePats project and contributors | CC0 |
| [FreePats Spanish Classical Guitar](https://freepats.zenvoid.org/Guitar/acoustic-guitar.html) | Roberto (FreePats) | CC0 |
| [FreePats Synth Bass](https://freepats.zenvoid.org/Synthesizer/synth-bass.html) | FreePats project and contributors | CC0 |
| [FreePats Synth Lead](https://freepats.zenvoid.org/Synthesizer/synth-lead.html) | FreePats project and contributors | CC0 |
| [FreePats Synth Pad](https://freepats.zenvoid.org/Synthesizer/synth-pad.html) | FreePats project and contributors | CC0 |
| [FreePats Upright Piano KW](https://freepats.zenvoid.org/Piano/acoustic-grand-piano.html) | Gonzalo and Roberto (FreePats) | CC0 |
| [Big Rusty Drums](https://github.com/sfzinstruments/karoryfer.big-rusty-drums) | Karoryfer Samples | CC0 |
| [Black and Green Guitars](https://shop.karoryfer.com/pages/free-black-and-green-guitars) | Karoryfer Samples | CC0 |
| [Bigcat Cello](https://github.com/sfzinstruments/karoryfer-bigcat.cello) | Karoryfer Lecolds x bigcat instruments (cellist Kamila Borowiak) | CC0 |
| [Body Percussion](https://github.com/sfzinstruments/body_percussion) | Karoryfer Samples | CC0 |
| [Caveman Cosmonaut](https://github.com/sfzinstruments/karoryfer.caveman-cosmonaut) | Karoryfer Samples | CC0 |
| [Emilyguitar](https://shop.karoryfer.com/pages/free-emilyguitar) | Karoryfer Samples | CC0 |
| [Frankensnare](https://github.com/sfzinstruments/karoryfer.frankensnare) | Karoryfer Samples | CC0 |
| [Growlybass](https://github.com/sfzinstruments/karoryfer.growlybass) | Karoryfer Samples | CC0 |
| [The Hat With The Phat](https://github.com/sfzinstruments/Karoryfer.TheHatWithThePhat) | Karoryfer Samples | CC0 |
| [Meatbass](https://github.com/sfzinstruments/karoryfer.meatbass) | Karoryfer Samples | CC0 |
| [Shinyguitar](https://shop.karoryfer.com/pages/free-shinyguitar) | Karoryfer Samples | CC0 |
| [Sneakybass](https://shop.karoryfer.com/pages/free-sneakybass) | Karoryfer Samples | CC0 |
| [String Cyborgs](https://shop.karoryfer.com/pages/free-string-cyborgs) | Karoryfer Samples | CC0 |
| [Swirly Drums](https://github.com/sfzinstruments/karoryfer.swirly-drums) | Karoryfer Samples | CC0 |
| [Unruly Drums](https://github.com/sfzinstruments/karoryfer.unruly-drums) | Karoryfer Samples | CC0 |
| [War Tuba](https://github.com/sfzinstruments/karoryfer.war-tuba) | Karoryfer Samples | CC0 |
| [Digital Audio](https://kenney.nl/assets/digital-audio) | Kenney (kenney.nl) | CC0 |
| [Impact Sounds](https://kenney.nl/assets/impact-sounds) | Kenney (kenney.nl) | CC0 |
| [Interface Sounds](https://kenney.nl/assets/interface-sounds) | Kenney (kenney.nl) | CC0 |
| [RPG Audio](https://kenney.nl/assets/rpg-audio) | Kenney (kenney.nl) | CC0 |
| [Sci-fi Sounds](https://kenney.nl/assets/sci-fi-sounds) | Kenney (kenney.nl) | CC0 |
| [Meta Piano, Steel Guitar and Nylon Guitar](https://github.com/facebookincubator/Meta-open-sound) | Meta Creative Audio, Meta Platforms, Inc. | CC0 |
| [MuseScore_General](https://ftp.osuosl.org/pub/musescore/soundfont/MuseScore_General/) | S. Christian Collins; FluidR3 by Frank Wen; FluidR3Mono by Michael Cowgill; MuseScore | MIT |
| [512 Sound Effects (8-bit style)](https://opengameart.org/content/512-sound-effects-8-bit-style) | SubspaceAudio (Juhani Junkala) | CC0 |
| [Osiris Piano](https://shop.karoryfer.com/pages/free-osiris-piano) | Karoryfer Samples x Versilian Studios | CC0 |
| [Salamander Grand Piano V3](https://archive.org/details/SalamanderGrandPianoV3) | Alexander Holm | Public domain declaration |
| [Splendid Grand Piano](https://github.com/sfzinstruments/SplendidGrandPiano) | AKAI Professional (samples); SFZ by sfzinstruments | Public domain declaration |
| [University of Iowa Musical Instrument Samples](https://theremin.music.uiowa.edu/MIS.html) | Lawrence Fritts and the University of Iowa Electronic Music Studios | Unrestricted use; notice included |
| [Versilian Community Sample Library](https://github.com/sgossner/VCSL) | Versilian Studios LLC (Sam Gossner) | CC0 |
| [Virtuosity Drums](https://github.com/sfzinstruments/virtuosity_drums) | Versilian Studios x Karoryfer Samples (drummer Austin McMahon) | CC0 |
| [VSCO 2 Community Edition](https://github.com/sgossner/VSCO-2-CE) | Versilian Studios LLC (Sam Gossner) | CC0 |
| Honeydew procedural sounds | The Honeydew contributors | CC0 |

## DS Studio 新增代码

- DS 系列插件（`crates/ds-*`）和 `ds-kit` 等 DS Studio 新增代码由 DS Studio Mobile 贡献者维护，按 GPL-3.0-or-later 提供；在本发行版中作为整体按 GPL-3.0 分发。
- 其中从 Gridline 移植的部分同时受 Gridline 的 GPL-3.0 许可约束，并已在上一节注明；文件头中包含来源说明。
- 若某个 DS 插件基于其他第三方代码（未在本文列出的），发布前必须把该来源、版权和许可证补进本文件。
