# Zenden Android receiver

Open `android/` as a project in Android Studio. Use Android SDK API 36 and a
Gradle JDK 17 or 21. The app supports Android API 30 and later. From the
repository root on Windows, build it with:

```powershell
.\android\gradlew.bat -p android assembleDebug
```

## Use one Android device as a Windows display over USB

Use a Windows x64 test machine with the signed IddCx sample package staged.
The [IddCx lab](../docs/IDDCX-LAB.md#exercise-the-package-in-the-windows-guest)
covers test signing and staging the INF. The app creates the software device
when you click **Add Android display**.

1. Connect the Android device by USB, enable USB debugging and accept the
   phone's prompt for this PC. Run `adb devices` and note the serial shown as
   `device`. Replace `<serial>` in the commands below.
2. Install the APK. Open Zenden on Android and tap **Iniciar por USB**.

   ```powershell
   adb -s <serial> install -r android/app/build/outputs/apk/debug/app-debug.apk
   ```

3. Build the Windows application. In an elevated PowerShell on the Windows test
   target, run the launcher and enter the 32-character code shown on Android.

   ```powershell
   cargo build --release --locked --manifest-path windows/Cargo.toml
   .\windows\tools\Start-AndroidDisplay.ps1 -DeviceSerial <serial>
   ```

4. Click **Add Android display**. Select **Extend** in Windows Display settings.
   Click **Select extended display** in Zenden and pick the new monitor. Move a
   window to the added display and look for it on Android.
5. Click **Stop** in Zenden to end capture and remove the virtual display.
   Closing the sender closes the ADB forward. **Detener** closes reception on
   Android.

To add a second Android device, repeat these steps with its own serial and code.
Run its Windows launcher with `-DisplaySlot 2` and pick the second added monitor.
Each sender owns one virtual display and a private ADB forward. The preview uses
the existing 448 × 256 H.264 canvas. The [wire contract](../docs/PROTOCOL.md#android-usb-preview)
defines pairing and frame limits. Both builds passed. Interactive acceptance is
pending.

## Play the Windows test sequence in the emulator

Boot an Android Studio virtual device. Run `adb devices` and use the resulting
serial in place of `emulator-5554` below. Install and launch the debug app:

```powershell
adb -s emulator-5554 install -r android/app/build/outputs/apk/debug/app-debug.apk
adb -s emulator-5554 shell am start -n com.zenden.receiver/.ReceiverActivity
```

Tap **Probar patrón**. The app listens inside the emulator at `127.0.0.1:7800`.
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
