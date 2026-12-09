# 原型内置的上游源文件

以下目录是 crates.io 发布包的原样解包。应用的依赖版本由上一层的
`Cargo.lock` 固定；其余传递依赖由 Cargo 缓存提供。

| 目录 | 发布包 SHA-256 | 许可证 |
| --- | --- | --- |
| `gpui-kit-0.9.1` | `aca1dedfea73645b60b5893c9c16de0b1396f2cf4251d19e5f03a295c1b61879` | [上游 Apache-2.0](LICENSE-gpui-kit-APACHE)，对应 [v0.9.1](https://github.com/longbridge/gpui-kit/tree/39ab849a93b5f15507b969164d49891db8d5b470) |
| `gpui-pre-windows-0.3.12` | `7201762420222d5b5ce5bdf0056996199212a3349bfb2457a3a0238c688681f3` | [发布包内的 Apache-2.0](gpui-pre-windows-0.3.12/LICENSE-APACHE) |

Windows Release 构建由 Windows SDK 的 `fxc.exe` 编译上游 HLSL。将
`gpui-pre-windows` 放在原型目录内，可以让编译器在受限的构建进程中解析
同目录的包含文件。Cargo 的路径覆盖只改变取用位置。
