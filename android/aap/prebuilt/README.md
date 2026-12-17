# 预编译依赖

`android/aap/` 的 AAP（Audio Plugins For Android）宿主需要的、不属于本仓库的第三方件，放这里方便离线构建：

| 文件 | 来源 | 许可证 |
|---|---|---|
| `libandroidaudioplugin.so`、`include/` | [AAP (aap-core)](https://github.com/atsushieno/android-audioplugin) 的发行库，Android arm64 版 | MIT |
| `aap-classes.jar` | aap-core 的 Java/Kotlin 类（`org.androidaudioplugin.*`） | MIT |
| `kotlin-stdlib.jar` | Kotlin 标准库（2.x） | Apache-2.0 |
| `kotlinx-coroutines.jar` | kotlinx-coroutines-core（JVM） | Apache-2.0 |
| `r8.jar` | Google R8 / D8（用于把上面的 jar 和我们的类打成 `classes3.dex`） | BSD-3-Clause |

`android/aap/build.sh` 用 `libandroidaudioplugin.so` 与头文件编 `out/libaapbridge.so`；`android/aap/build-dex.sh`
用 `aap-classes.jar`、Kotlin 运行时和 `r8.jar` 打 `out/dex/classes.dex`。上游新版本可从各自发布页 / Maven Central 取：
`com.atsushieno:aap-core`、`org.jetbrains.kotlin:kotlin-stdlib`、`org.jetbrains.kotlinx:kotlinx-coroutines-core-jvm`、
`com.android.tools:r8`。
