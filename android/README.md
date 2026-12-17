# Zenden Android receiver

Open `android/` as a project in Android Studio. Use Android SDK API 36 and a
Gradle JDK 17 or 21. The app supports Android API 30 and later. From the
repository root on Windows, build it with:

```powershell
.\android\gradlew.bat -p android assembleDebug
```

## Connect over local Wi-Fi

Connect the PC and Android to the same network. On Android, choose **Compartir PC**
or **Compartir teléfono**, then **Wi-Fi local**. Android asks for capture consent
when sending its own screen. In Windows, use the USB/Wi-Fi button above the map to
select **Wi-Fi**. Nodes update automatically every ten seconds. Select the Android
node and choose **Enviar solicitud**. Compare the numbers shown on both screens
and choose **Vincular** in Android. Then choose **Confirmar coincidencia** in
Windows and pick the screen action in the PC map.
The discovery window expires after two minutes. For PC-to-Android video, you
can start another stream from the PC within two minutes of stopping it. On
Android, double-tap the video and choose **Salir de la transmisión** to stop
only the current stream. Switching to USB or choosing **Desconectar** closes
the Wi-Fi receiver. Sharing the Android screen again requires Android consent.

Wi-Fi uses a local IPv4 connection. Network isolation on guest Wi-Fi can prevent
connection. The initial Wi-Fi profile is 720p at up to 30 fps from Windows.
Live resolution switching and taps use USB.

When extending over USB, open **Toque** on the selected Windows display.
**Mover y arrastrar el ratón** uses the system cursor. **Táctil independiente**
sends up to two Windows touch contacts so apps with touch support can scroll
or pinch while the physical mouse is used elsewhere. Double-tap the video in
Android to open playback controls, including when touch is enabled.

When the phone shares its own screen, the semicircular **⋯** under its Windows
preview expands the video and hides the side panels when first clicked. In the
expanded view it opens the quality and Stop options. Both view sizes keep the
whole portrait or landscape image.

## Use one Android device as a Windows display over USB

1. Install the debug APK on Android. Connect by USB, enable USB debugging,
   and accept the phone's prompt for this PC. Open Zenden on both devices.
2. In the PC map, select the device node, open **Compartir pantalla**, then choose
   **Compartir ventana** or **Compartir pantalla completa**. Select the source and
   click **Transmitir selección**. Zenden pairs automatically over ADB.
3. For an independent display, choose **Extender escritorio** for the device node. Approve the Windows prompt when
   opening Zenden so the helper can prepare outputs as needed.
4. On Android, double-tap the video to show **Rellenar pantalla**,
   **Volver al vídeo**, or **Salir de la transmisión**. You can also click
   **Detener** on Windows. The last extended stream releases the virtual adapter.

Default Windows builds require the separately installed [Virtual Display Driver
x64 26.12.3](https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/tag/26.12.3)
by VirtualDrivers (MIT). Zenden checks the installed MttVDD DLL hash. Do not
enable permanent publisher trust or test signing. Only Windows needs the driver.
The Android receiver displays the negotiated video dimensions in the double-tap
menu. Explicit embedded IddCx builds remain available for the [lab](../docs/IDDCX-LAB.md).

Select each device in the same window. Five nodes fit per page. If all virtual
outputs are in use, **Ampliar y extender** rebuilds the group. Video may pause
briefly and Windows may rearrange application windows. Stopping a single stream
releases its output for reuse until the last extension closes the adapter.

Choose 540p or 720p during playback from the selected PC node or the Android
double-tap menu. On the PC, **Activar toque** enables single taps for the selected
extended screen. Each session starts with touch disabled.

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
