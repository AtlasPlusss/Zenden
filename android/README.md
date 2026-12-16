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
2. In the PC map, select the device node, open **Compartir pantalla**, then choose
   **Compartir ventana** or **Compartir pantalla completa**. Select the source and
   click **Transmitir selección**. Zenden pairs automatically over ADB.
3. For an independent display, choose **Extender escritorio** inside the same
   sharing menu and approve the Windows administrator prompt. Zenden identifies and streams an unused virtual output automatically.
4. On Android, double-tap the video to show **Rellenar pantalla**,
   **Volver al vídeo**, or **Salir de la transmisión**. You can also click
   **Detener** on Windows. The last extended stream releases the virtual adapter.

Default Windows builds require the separately installed [Virtual Display Driver
x64 26.12.3](https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/tag/26.12.3)
by VirtualDrivers (MIT). Zenden checks the installed MttVDD DLL hash. Do not
enable permanent publisher trust or test signing. Only Windows needs the driver.
The Android receiver displays the negotiated video dimensions in the double-tap
menu. Explicit embedded IddCx builds remain available for the [lab](../docs/IDDCX-LAB.md).

Connect and authorize all devices before starting the first extension. Select
each node in the same window and repeat step 3. Five nodes fit per page.
The number next to the model identifies the node, not the Windows display number.
Stop affects the selected stream. While any extension remains active its adapter
retains all outputs, including idle ones. If a later arrival needs a new output
and none is available, stop all extensions and start again with all devices connected.
Multiple outputs require the default driver location to be unused. Zenden never
overwrites a pre-existing C:\VirtualDisplayDriver directory.
The current apps offer 720p at 15, 30 or 60 fps and a lighter 540p at 60 fps
under **Ajustes**. The default is 720p at 30 fps. Tap the profile button to cycle modes. The
60 fps option requires a compatible AVC decoder, and the app falls back to a
supported profile when needed. The displayed USB rate and drop count measure
the Windows sender. The same panel includes the capture cursor setting.

### See the phone screen in Windows

1. Open Zenden on Android, tap **Compartir con PC** and grant Android's screen
   capture permission. Android displays an active sharing notification.
2. In the Windows app select the **Android** card and click **Ver pantalla del
   móvil**. The video plays in the same window.
3. To stop, click **Detener** in Windows or the sharing notification on Android.
   Approve a new Android capture request to start another session.

Use both current builds to keep the phone preview in the correct orientation
when the phone rotates in a sharing session. The Windows source list highlights
the chosen source and enables **Transmitir selección** after selection.

See the [wire contract](../docs/PROTOCOL.md#android-usb-preview).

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
