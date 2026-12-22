# 4dm 原生音频

Windows 客户端通过 CPAL 使用 WASAPI。Opus 编解码器 `opus1` 和音频处理库 `sonora` 随程序一起编译，无需安装浏览器、FFmpeg 或单独的 Opus DLL。主要音频依赖的许可见 [LICENSE-AUDIO](LICENSE-AUDIO)。

## 通话集成

- `Audio::configured(input, output)` 接收两个可选设备名称，启动时只尝试打开播放设备。`mic(true)` 才开始采集，`mic(false)` 释放麦克风并丢弃待发送的语音。`deafen(true)` 只停播远端声音，麦克风和系统声音共享独立控制。
- 社区语音、好友通话和录音试听使用 `microphone_processing(mode, aec, agc)`，`None` 关闭降噪。麦克风线程按 48 kHz 单声道、每帧 480 个样本处理，依次经过可选的 AEC3、降噪模型、可选的 AGC2 和强力档的噪声门。系统共享音轨不走这条路径。
- `Light` 使用 RNNoise。`Smart` 和 `Strong` 使用 [dfn3_rs](https://github.com/TanixLu/dfn3_rs) 内置的 [DeepFilterNet3](https://github.com/Rikorose/DeepFilterNet) 权重，算法延迟 30 毫秒。智能档限制衰减至 24 dB，强力档使用全量降噪，并根据局部信噪比及增益前的能量控制噪声门。两档互切时保留模型历史，切换模型或关闭降噪会释放状态。
- `options(noise, aec, agc)` 分别控制降噪、回声消除和自动数字增益。三项默认开启。回声消除使用本地通话混音作为参考，自动增益不会改变系统录音音量。
- `poll()` 返回单声道、48 kHz、20 ms 的原始 Opus 包，语音目标码率为 40 kbps。`receive` 按音轨 ID 独立解码及混音。离开通话时用 `remove` 清除对应的每条音轨。
- `system_audio(true)` 开启默认播放设备的回环采集。`poll_system()` 返回目标码率为 80 kbps 的独立单声道 Opus 包。**系统声音包含来电、通知及通话对方的声音。** 每次共享前需征得同意，并在停止共享、共享失败或被中断时调用 `system_audio(false)`。应用用正 ID 标识语音，负 ID 标识同一成员的系统声音。

## 切换设备与音量

- `devices()` 返回输入和输出设备名称列表以及系统默认设备的名称。同名设备带序号，`None` 代表跟随系统默认设备。用 `select_input(name)` 和 `select_output(name)` 切换设备。麦克风关闭时，切换输入只记录选择并检查设备名称。切换通话输出不会改变系统声音共享的来源。
- 设备切换失败会关闭相应的旧音频流，保留新选择。指定耳机离线时保持静音，不会自动转到扬声器。只要所选麦克风可用，仍可正常发言。
- 通话期间每秒调用 `refresh_devices()`，在设备恢复时重新连接播放端。活动麦克风或播放设备超过两秒未收到回调时尝试重建音频流。若麦克风或回环设备失效且重连失败，相应的采集会停止，需要再次手动开启。调用 `mic_enabled()` 和 `system_enabled()` 同步界面，用 `take_error()` 读取设备提示。
- `volumes(mic, output, system)` 分别控制麦克风增益、播放总音量和远端系统声音音量。`peer_volume(id, percent)` 同时控制该成员的两路声音。各项范围为 0% 至 200%，默认 100%，多级音量相乘后限幅。麦克风增益在自动增益处理之后生效，设为 0% 时依然保持采集，关闭设备请使用 `mic(false)`。

## 独立验证

在仓库根目录运行 `cargo test --manifest-path native-audio/Cargo.toml --locked -- --nocapture`。测试使用模拟设备列表、合成音调、白噪声和延迟回声，覆盖离线输出、静音状态、实时音量、Opus 编解码、采样率转换、分轨混音和音频处理。测试不会打开真实音频设备。设备插拔、扬声器回声、蓝牙延迟和系统声音回环仍需在目标设备上验证。
