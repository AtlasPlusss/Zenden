# Zenden Android receiver

Open `android/` as a project in Android Studio. Use Android SDK API 36 and a
Gradle JDK 17 or 21. The app supports Android API 30 and later. From the
repository root on Windows, build it with:

```powershell
.\android\gradlew.bat -p android assembleDebug
```

## Use one Android device as a Windows display over USB

1. Install the debug APK on Android. Connect by USB, enable USB debugging,
   and accept the phone's prompt for this PC. Open Zenden on both devices.
2. When the PC reports the phone is ready, click **Compartir con USB** and
   select an existing window or display. Zenden finds ADB from the Android SDK
   or the Windows application path. The apps pair automatically when capture
   starts.
3. For an independent display, click **Extender escritorio** and approve the
   Windows administrator prompt. In the elevated Zenden window, click
   **Añadir pantalla**. Use **Extend** in Windows Display settings,
   then click **Elegir pantalla** in Zenden and select the added monitor.
4. On Android, double-tap the video to show **Rellenar pantalla**,
   **Volver al vídeo**, or **Salir de la transmisión**. You can also click
   **Detener** on Windows. In extended mode, Windows removes the session's
   virtual device.

Extended mode requires a test Windows target that accepts the IddCx driver's
test signature. A handoff EXE built with `ZENDEN_TEST_DRIVER` stages the embedded
package when you click **Añadir pantalla**. The environment variable points to
the signed driver folder with the sample's license. See the [IddCx lab](../docs/IDDCX-LAB.md#prepare-a-signed-test-package)
for the driver setup on the test target.

For a second device, open another Zenden window and use **Pantalla 2**. With
multiple Android devices attached, enter the desired device's serial in each
window. The preview uses a 448 × 256 H.264 canvas. See the [wire contract](../docs/PROTOCOL.md#android-usb-preview).

## Play the Windows test sequence in the emulator

Boot an Android Studio virtual device. Run `adb devices` and use the resulting
serial in place of `emulator-5554` below. Install and launch the debug app:

```powershell
adb -s emulator-5554 install -r android/app/build/outputs/apk/debug/app-debug.apk
adb -s emulator-5554 shell am start -n com.zenden.receiver/.ReceiverActivity
```

Open **Opciones** and tap **Probar patrón**. The app listens inside the emulator
at `127.0.0.1:7800`.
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
