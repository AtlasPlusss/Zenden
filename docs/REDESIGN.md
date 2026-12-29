# Zenden 2.0: remodelado

Estado: **propuesta**, pendiente de aprobación del owner (cambio de lenguaje/arquitectura,
ver AGENTS.md). Fecha: 2026-12-28. Orden acordado: primero el diseño en Figma, luego código.

## 1. Pedido del owner

- Escritorio en Rust; app con **Tauri** (Rust). Muy ligera en CPU/GPU, RAM y peso.
- Cable (USB) y Wi-Fi con estos modos:

  | Modo | 30 Hz | 60 Hz | 120 Hz (extra) |
  |---|---|---|---|
  | 480p (854×480) | sí | – | – |
  | 720p (1280×720) | sí | sí | sí |
  | 1080p (1920×1080) | sí | sí | sí |

- Rediseño de la app del teléfono y del escritorio en Figma (2 páginas: App y Desktop).
- Escritorio con 3 temas: **Claro** y **Oscuro** (glass minimalista) y **EVA** (morado
  `#521C8F`/negro `#0F0A1A`, verde ácido `#B5F23A`, cortes en diagonal, líneas finas,
  tipografía display + monoespaciada, como la referencia).
- Reevaluar el driver de pantalla virtual y la transmisión de imagen.
- Al abrir el programa de PC, **buscar solo** los teléfonos/tablets por USB y Wi-Fi que
  tengan Zenden instalado. Al elegir uno, **la app se abre sola en el teléfono y se conecta**.
- Alcance: solo dos funciones, en este orden:
  1. **Extender escritorio** (el teléfono es un monitor más de Windows).
  2. **Ver el teléfono en el PC** (Android → PC).
  Queda **descartado** duplicar/espejar la pantalla del PC en el teléfono.

## 1b. Búsqueda y apertura automática

Hoy: Wi-Fi ya se descubre por broadcast UDP (`windows/src/lan.rs`, puerto 7803). Por USB no
se busca ni se abre la app.

- **USB, con depuración USB activada:** el PC lista los equipos por ADB, comprueba que
  `com.zenden.receiver` esté instalado (`pm list packages`) y abre la app con `am start`.
  Se conecta sola, sin tocar el teléfono.
- **USB, sin depuración (recomendado para usuarios normales):** modo *Android Open
  Accessory*. El PC pone el teléfono en modo accesorio y Android abre Zenden. La primera vez
  pregunta "¿Abrir Zenden?"; con "usar siempre" las siguientes veces se abre sola.
  Requiere trabajo nuevo en ambos lados; a evaluar.
- **Wi-Fi:** el PC no puede abrir una app que no está corriendo. La app deja un servicio
  liviano que responde al descubrimiento (broadcast actual o mDNS `_zenden._tcp`). Al elegir
  el equipo en el PC:
  - con el permiso "mostrar sobre otras apps", la app se abre sola;
  - sin ese permiso, Android solo deja mostrar una notificación "Conectar con PC" que hay
    que tocar (Android 10+ bloquea abrir apps desde segundo plano).
- **Android → PC:** Android obliga a aceptar el aviso "Empezar a compartir pantalla" en
  cada sesión. No se puede saltar; queda en un toque.
- El servicio en segundo plano gasta algo de batería; se podrá apagar en Ajustes.

## 2. Interpretación de "Tauri"

Tauri 2 sirve para escritorio y Android. Propuesta:

- **Escritorio:** Tauri 2. El motor (captura, encoder, red, pantalla virtual, input) queda
  en Rust nativo; la interfaz es HTML/CSS mínimo sin framework pesado (o Svelte/Solid
  compilado). WebView2 ya viene en Windows 11, así que el instalador queda en ~5–10 MB.
  La UI solo se abre para configurar; con la ventana cerrada vive en la bandeja y el
  WebView se destruye para no gastar RAM.
- **Teléfono:** Tauri 2 Android para pantallas y ajustes, pero **el video no pasa por el
  WebView**: un plugin nativo (Kotlin, o Rust por JNI) decodifica con `MediaCodec`
  directo a un `SurfaceView`. Un WebView no puede mostrar 1080p/120 con baja latencia.
  El toque se lee en esa misma vista nativa.

**Decisión del owner (2026-12-28): la app del teléfono va en Tauri 2**, para compartir
interfaz y lógica con el PC. Nota técnica: Tauri Android ocupa algo más que el Kotlin actual
(~5–8 MB); la fluidez la dan el plugin nativo de video y el encoder por hardware, no el
framework. Video, toque y servicio en segundo plano van en el plugin nativo.

**Confirmado:** lo descartado es el espejo del PC en el teléfono. Extender el escritorio
al teléfono sigue siendo la función principal.

## 2b. Pantallas diseñadas (Figma)

- PC: Dispositivos (cuadrícula de tarjetas), menú de códec, ventana "Ver teléfono".
- Teléfono (Claro, Oscuro, EVA): Listo, Solicitud del PC, Extendiendo (horizontal),
  Opciones con doble toque (imagen ajustar/rellenar, toque mouse/táctil, calidad, volver,
  desconectar), Reconectando, Ver en PC, Ajustes.
- PC, Ajustes (8 secciones, 3 temas):
  - **General:** iniciar con Windows, minimizar a la bandeja, conectar al último equipo,
    tema, actualizaciones automáticas.
  - **Predeterminados** (para equipos nuevos): función, conexión preferida, posición de la
    pantalla, orientación, calidad, códec, toque, imagen ajustar/rellenar.
  - **Conexión:** segundos que se mantiene la pantalla si se corta, reconectar solo, aviso en
    el teléfono, buscar por USB/Wi-Fi/ambos, mostrar equipos nuevos.
  - **Rendimiento:** modo ahorro (no enviar si el escritorio no cambia), prioridad
    latencia/calidad, límite de datos en Wi-Fi, bajar calidad si hay cortes.
  - **Equipos de confianza:** renombrar y quitar.
  - **Audio y control:** audio del PC en el teléfono, controlar el teléfono desde el PC.
  - **Atajos e indicadores:** píldora de latencia, aviso al conectar, atajos de teclado.
  - **Acerca de:** versiones PC/teléfono, licencias, encoders detectados, driver con
    reinstalar, copiar diagnóstico (incluye motivos de desconexión).

**Nuevas funciones aprobadas por el owner (2026-12-28)**, fuera del alcance anterior;
se implementan después de extender escritorio y Android → PC:
- Audio del PC en el teléfono.
- Controlar el teléfono desde el PC con mouse y teclado (ventana "Ver teléfono").
- Actualizaciones automáticas. Requiere publicar versiones (por ejemplo GitHub Releases)
  y firmar los paquetes; es la única función que usa internet.

## 3. Transmisión de imagen: hallazgos y cambios

Hoy (código en `windows/src/capture.rs`, `codec.rs`, `live.rs`):

1. Windows Graphics Capture en GPU → **copia a CPU**.
2. Conversión BGRA→NV12 **en CPU** (`convert_bgra`).
3. Encoder **H.264 por software de Microsoft** (`CLSID_MSH264EncoderMFT`), perfil Baseline.
4. Resoluciones fijas en tiempo de compilación (`LIGHT_*`, `HD_*`).

Esto es lo que más gasta y lo que impide 1080p60/120 de forma estable. Cambios propuestos:

- **Encoder por hardware** (NVENC en la GTX 1650, Quick Sync en Intel, AMF en AMD) usando
  el MFT de hardware de Media Foundation (`MFTEnumEx` + `MFT_ENUM_FLAG_HARDWARE`), sin
  dependencias nuevas. El software queda solo como respaldo.
- **Todo en GPU, sin copias a CPU:** textura capturada → `ID3D11VideoProcessor`
  (BGRA→NV12 y escalado) → encoder con `IMFDXGIDeviceManager`.
- **Captura:** mantener WGC con `MinUpdateInterval` según el modo (30/60/120) y sin enviar
  frames si no cambió nada (ahorra batería y red en escritorio quieto). Evaluar Desktop
  Duplication solo si WGC no llega a 120 Hz.
- **Códec:** H.264 por defecto (todo teléfono lo decodifica); HEVC opcional si ambos lados
  lo soportan (mitad de bitrate, útil en Wi-Fi y 120 Hz).
- **Elección de códec y encoder por el usuario** (en el PC, por dispositivo):
  - *Automático* (recomendado): el mejor que soporten el PC y el teléfono.
  - Formato: **H.264**, **H.265/HEVC** o **AV1**.
  - Encoder: **NVIDIA NVENC**, **Intel Quick Sync**, **AMD AMF** o **CPU (software)**.
  - Solo se muestran las combinaciones que el encoder del PC y el decoder del teléfono
    soportan; las demás aparecen desactivadas con el motivo. Ejemplo: la GTX 1650 hace
    H.264 y HEVC pero no AV1.
  - En Android → PC se elige el formato del encoder del teléfono (H.264/HEVC) en la app.
  - Si el códec elegido falla al iniciar, se vuelve a Automático y se avisa.
- **Modos dinámicos:** resolución/fps negociados en tiempo de ejecución en vez de
  constantes. 120 Hz solo se ofrece si la pantalla del teléfono lo soporta.
- **Bitrate guía (H.264):** 480p30 ≈ 3 Mbps · 720p60 ≈ 10 · 1080p60 ≈ 20 · 1080p120 ≈ 35.
  Control de bitrate adaptativo en Wi-Fi según la cola de envío.
- **Transporte:** USB por `adb forward` (ya funciona). Wi-Fi: mantener TCP+TLS al inicio,
  con `TCP_NODELAY` y descarte de frames viejos; pasar a UDP con FEC solo si las pruebas
  muestran tirones a 120 Hz.

## 3b. Referencia: proyecto Calco del owner (solo por su chat, sin código)

- Usa Virtual Display Driver firmado por SignPath: es el mismo MttVDD 26.12.3.103 ya
  instalado en el PC (verificado con pnputil), no una versión distinta. Crea el monitor al transmitir y lo quita al detener; nunca apaga los físicos.
- Logra 1080p a ~117 fps y 28–31 ms por USB.
- Wi-Fi probablemente por UDP, con emparejamiento por código de 6 dígitos y cifrado.
- "Ver en PC" sin el aviso de Android, probablemente con un servidor lanzado por ADB al
  estilo scrcpy (requiere depuración USB).

Adoptamos: el mismo driver ya instalado, UDP para Wi-Fi (con TCP de respaldo) y el método por ADB
para "Ver en PC" cuando haya depuración USB; si no, el aviso normal de Android.

## 4. Driver de pantalla virtual: reevaluación

Para **extender** el escritorio de Windows hace falta un monitor que Windows crea que existe.
Opciones:

| Opción | Veredicto |
|---|---|
| Sin driver (solo duplicar pantalla) | No cumple "pantalla extendida". |
| Adaptador HDMI "dummy" físico | Funciona, pero es hardware extra. Solo como plan B. |
| Driver IddCx propio | Requiere firma de Microsoft (certificado EV, de pago) y mucho trabajo. No ahora. |
| **MttVDD (IddCx, actual)** | **Mantener**, pero cambiar cómo se usa. |

Cambios al uso del driver:

- **Arreglar el crash al desconectar:** hoy, si se corta el USB/Wi-Fi, Zenden borra el
  monitor al instante y Windows reordena ventanas y tumba juegos a pantalla completa
  (evidencia: 3 de 3 cierres de ETS2, ver STATUS). La pantalla virtual debe sobrevivir al
  corte, esperar la reconexión automática, y solo quitarse al pulsar Detener, al salir, o
  tras un tiempo de gracia configurable con aviso.
- Monitor con modos 30/60/120 Hz declarados en el driver.
- Instalación y actualización del driver dentro del instalador, con versión fijada.
- Registrar el motivo de cada desconexión (USB, Wi-Fi, error de encoder, app cerrada).

## 5. Otras mejoras

- Reconexión automática por USB y Wi-Fi sin volver a emparejar.
- Indicadores en vivo: latencia, fps reales, bitrate, encoder usado (HW/SW).
- Una sola pantalla de estado por dispositivo, con calidad y modo de toque.
- Inicio con Windows y bandeja del sistema.

## 6. Plan por fases

Cada fase: rama propia desde `develop`, PR a `develop`, validación (fmt, clippy, tests,
build) y prueba en hardware real antes de cerrarla. Una fase solo empieza cuando la
anterior funciona, salvo las marcadas como paralelas.

### Fase 0 · Base (hecha en parte)
- Diseño en Figma aprobado. Decisiones registradas: Tauri en PC y teléfono, sin espejo,
  funciones nuevas aprobadas.
- Pendiente: commit de este plan; actualizar AGENTS.md/ARCHITECTURE.md/ROADMAP.md con el
  nuevo alcance (Tauri, teléfono completo, audio, control, actualizaciones); ADR del
  motor de video.
- **Medición de referencia** del sistema actual: CPU, GPU, fps, latencia y memoria a 720p
  y 1080p por USB. Sin esto no se puede demostrar la mejora.
- **Hecho cuando:** plan en `develop`, docs al día y números de referencia guardados.

### Fase 1 · Motor de video por hardware (PC)
- Conversión BGRA→NV12 y escalado en GPU (`ID3D11VideoProcessor`).
- Encoder por hardware vía Media Foundation (NVENC, Quick Sync, AMF) con texturas D3D11,
  baja latencia, sin B-frames; CPU como respaldo.
- Detección de encoders disponibles y negociación de códec con el teléfono
  (H.264, HEVC, AV1 si ambos lo soportan; Automático por defecto).
  *Decidido el 2026-12-29:* la elección y negociación de códec pasan a las fases 3 y 4
  (protocolo y pantallas nuevas en Tauri). El motor ya soporta H.264 y HEVC; por USB se
  usa H.264 por hardware.
- Modos dinámicos: 480p30, 720p30/60/120, 1080p30/60/120, sin constantes de compilación.
- **Hecho cuando:** 1080p60 estable por USB con el receptor actual, CPU claramente menor
  que la referencia, y 1080p120 medido (aunque no llegue aún a 120).

### Fase 2 · Pantalla virtual robusta
- El monitor sobrevive a cortes: tiempo de gracia configurable, reconexión automática,
  se quita solo con Detener, al salir o al vencer el tiempo.
- Modos 30/60/120 Hz declarados en el driver.
- Registro del motivo de cada desconexión.
- Comprobación del driver al iniciar (instalado, versión, estado).
- **Hecho cuando:** desenchufar el cable en plena partida no cierra el juego ni mueve
  ventanas, y al reconectar vuelve la imagen sola.
- *Estado 2026-12-29:* implementados el tiempo de gracia (fijo en 2 min hasta la pantalla
  de Ajustes), la reconexión automática sobre el mismo monitor, el registro de motivos en
  `%LOCALAPPDATA%\Zenden\disconnects.log`, la comprobación del driver al abrir y los modos
  30/60/120 Hz en `option.txt`. Prueba de desenchufar en plena partida: PASSED (el juego siguió y la imagen volvió sola).

### Fase 3 · App del teléfono en Tauri (extensión)
- Proyecto Tauri 2 Android con plugin nativo: decodificación `MediaCodec` en modo baja
  latencia a `SurfaceView`, toque (mouse/táctil, gestos actuales), servicio en primer plano.
- Pantallas del Figma: Listo, Solicitud, Extendiendo, Opciones (doble toque),
  Reconectando, Ajustes; 3 temas.
- Mismo protocolo que el PC (sin romper compatibilidad durante la transición).
- **Hecho cuando:** reemplaza a la app Kotlin para extender por USB a 1080p60 y 120 Hz en
  un teléfono real.

### Fase 4 · App de escritorio en Tauri
- El motor Rust pasa a ser una biblioteca; Tauri es solo la interfaz.
- Pantallas del Figma: Dispositivos, menú de códec, Ajustes (8 secciones), 3 temas.
- Bandeja del sistema, iniciar con Windows; la ventana cerrada no consume WebView.
- **Hecho cuando:** todo lo que hace la UI Win32 actual se hace desde Tauri. Puede
  avanzar en paralelo a la fase 3.

### Fase 5 · Búsqueda y apertura automática
- USB: listar equipos por ADB, comprobar que Zenden esté instalado, abrir la app y
  conectar sola.
- Wi-Fi: servicio liviano en el teléfono que responde al descubrimiento; apertura
  automática con permiso "Mostrar sobre otras apps" o notificación si no lo hay.
- Emparejamiento con código de 6 dígitos y lista de equipos de confianza.
- **Hecho cuando:** al abrir Zenden en el PC aparecen los equipos y elegir uno abre la app
  del teléfono y conecta sin tocarlo (con los permisos dados).

### Fase 6 · Wi-Fi
- Transporte UDP con cifrado estándar, recuperación de pérdidas y control de bitrate;
  TCP como respaldo si la red bloquea UDP.
- Reconexión automática y cambio USB ↔ Wi-Fi.
- **Hecho cuando:** 1080p60 fluido en Wi-Fi 5/6 GHz con latencia medida y reportada.

### Fase 7 · Ver el teléfono en el PC (Android → PC)
- Método por ADB tipo scrcpy si hay depuración USB (sin aviso en cada sesión);
  si no, el aviso normal de Android.
- Encoder del teléfono por hardware, códec elegible en la app.
- Ventana "Ver teléfono" del Figma: rotar, pantalla completa, captura, detener.
- **Hecho cuando:** funciona por USB y Wi-Fi en un teléfono real, con latencia medida.

### Fase 8 · Funciones nuevas aprobadas
- Audio del PC en el teléfono.
- Controlar el teléfono desde el PC con mouse y teclado.
- Atajos de teclado e indicadores.
- Actualizaciones automáticas (publicación de versiones firmadas).

### Fase 9 · Instaladores, pulido y retiro de lo viejo
- Instalador de Windows con el driver incluido; APK firmado.
- Pruebas largas, reconexión, varios teléfonos a la vez.
- Retirar la UI Win32, la app Kotlin y el código de espejo PC → teléfono.
- **Hecho cuando:** instalación limpia en un PC sin nada previo funciona de punta a punta.
