# Zenden Android receiver

Open `android/` as a project in Android Studio. Use Android SDK API 36 and a
Gradle JDK of at least 17. The app supports Android API 30 and later. From the
repository root on Windows, build it with:

```powershell
.\android\gradlew.bat -p android assembleDebug lintDebug
```

## Play the Windows test sequence in the emulator

Boot an Android Studio virtual device. Run `adb devices` and use the resulting
serial in place of `emulator-5554` below. Install and launch the debug app:

```powershell
adb -s emulator-5554 install -r android/app/build/outputs/apk/debug/app-debug.apk
adb -s emulator-5554 shell am start -n com.zenden.receiver/.ReceiverActivity
```

Tap **Iniciar receptor**. The app listens inside the emulator at `127.0.0.1:7800`.
Forward an ephemeral Windows loopback port to it and send the synthetic video:

```powershell
$port = adb -s emulator-5554 forward tcp:0 tcp:7800
cargo run --manifest-path windows/Cargo.toml --locked --bin zenden-peer -- send $port
adb -s emulator-5554 forward --remove "tcp:$port"
```

Expect a changing color pattern and **Reproducción completa: 24 fotogramas**.
**Detener** closes the listener. Leaving the app stops the receiver as well.
The app decodes the [ZDS1](../docs/PROTOCOL.md#independent-synthetic-h264-receiver)
diagnostic with Android [MediaCodec](https://developer.android.com/reference/android/media/MediaCodec).
Desktop extension and authenticated cross-device delivery are later milestones.
