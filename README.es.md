# MiniBook Toolkit

[English](README.md) · [Русский](README.ru.md) · [Deutsch](README.de.md) · **Español** · [Français](README.fr.md) · [Português](README.pt-BR.md) · [中文](README.zh.md) · [日本語](README.ja.md)

[![Latest release](https://img.shields.io/github/v/release/geladons/minibook-toolkit?logo=github&label=release&color=2878d0)](https://github.com/geladons/minibook-toolkit/releases/latest)
[![Total release downloads](https://img.shields.io/github/downloads/geladons/minibook-toolkit/total?label=downloads&color=13865c&cacheSeconds=300)](https://github.com/geladons/minibook-toolkit/releases)
[![GitHub stars](https://img.shields.io/github/stars/geladons/minibook-toolkit?logo=github&label=stars&color=e5aa24&cacheSeconds=300)](https://github.com/geladons/minibook-toolkit/stargazers)

[![Licencia: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Plataforma: Windows · Linux](https://img.shields.io/badge/platform-Windows%20%C2%B7%20Linux-lightgrey.svg)](#estado)
[![Rust: edición 2021](https://img.shields.io/badge/rust-edition%202021-orange.svg)](#tecnologías)

**El centro de control que el CHUWI MiniBook X nunca recibió de fábrica — modos de energía, forense del consumo de batería en suspensión, telemetría del ventilador y la batería, cuidado de la pantalla — en una única y diminuta utilidad de bandeja sin controladores. En cualquier otro PC con Windows funciona como un conmutador rápido de modos Eco / Normal / Max.**

<p><img src="docs/screenshots/panel.png" height="540" alt="Panel desplegable: tarjetas de modo, controles rápidos del sistema, telemetría en vivo de batería/CPU/ventilador"></p>

## Estado

Implementación clean-room desde cero, `0.19.0`, licencia MIT, sin código ni recursos de terceros. Windows es la plataforma principal verificada: el desarrollo y la validación se realizaron en un CHUWI MiniBook X real de uso diario (Intel U300), y cada medición observable externamente quedó registrada en [`AGENT_LOG.md`](AGENT_LOG.md). El backend de Linux está implementado contra `power-profiles-daemon` y verificado por compilación, pero aún no se ha ejecutado en hardware Linux físico. **527 pruebas automatizadas superadas.** El instalador 0.19.0 se probó sobre una copia de la app en ejecución.

## Capturas de pantalla

El panel desplegable se ancla al borde de la bandeja mediante el documentado `Shell_NotifyIconGetRect` — clic derecho en el icono. El clic izquierdo abre el centro de control; Mayús+clic derecho abre el menú clásico de reserva. La telemetría en vivo (vatios de batería, CPU, RPM del ventilador) solo se actualiza mientras el panel es visible; en pantallas cortas y anchas, el panel se reordena en dos columnas según la escala de texto actual de Windows:

<table>
<tr>
<td><img src="docs/screenshots/widget.png" alt="Widget flotante"></td>
<td><img src="docs/screenshots/settings-overview.png" alt="Vista general de ajustes con estado en vivo de la máquina" width="510"></td>
</tr>
<tr>
<td align="center"><em>Widget flotante sin bordes: tres botones de modo, línea compacta de telemetría, chips de Agent / Screen / Display-off.</em></td>
<td align="center"><em>Ajustes → Vista general: estado en vivo de la máquina, inicio automático, idioma — una sola ventana para todo, sin editar TOML.</em></td>
</tr>
</table>

![asistente de primer inicio](docs/screenshots/onboarding.png)

*Las instalaciones realmente nuevas reciben un asistente de primer inicio de una sola vez: un análisis honesto de solo lectura que no activa nada ocultamente y puede omitirse en cualquier momento. Nunca aparece una segunda vez — ni en instalaciones actualizadas.*

## Qué hace

**Gestión de energía — sin controladores, sin servicios, sin derechos de administrador**

- **Tres modos — Eco / Normal / Max** — con un clic desde el desplegable de bandeja, el widget flotante, teclas de acceso rápido o el menú clásico. Cambian tanto el plan de energía clásico *como* el control deslizante moderno de Windows 11; las llamadas sensibles a la latencia se ejecutan dentro del proceso, fuera del hilo de UI.
- **Estado efectivo honesto.** Los cambios externos de plan (por la propia Windows u otra utilidad) se detectan en ~2 segundos mediante la notificación documentada del registro — todas las superficies muestran lo que la máquina realmente ejecuta, no el último clic.
- **Modo agente** — la suspensión por inactividad y la suspensión al cerrar la tapa están desactivadas, mientras la pantalla sí puede apagarse para ahorrar energía. El modo agente no anula una acción explícita del botón de encendido. **Mantener pantalla activa** — la pantalla nunca se apaga. Ambos interruptores son persistentes, se restauran al inicio, capturan el estado original del sistema antes de la primera escritura y lo devuelven al desactivarse — un fallo en cualquier punto de la secuencia no puede confundir las escrituras de la app con datos del usuario.
- **Apagar pantalla ahora** — el monitor se apaga al instante mientras todo sigue funcionando; elemento de menú, botón del panel, chip del widget y tecla de acceso rápido.
- **Acciones del botón de encendido y de cierre de tapa** — el rango documentado completo de acciones con ramas independientes para CA/batería, reflejando la granularidad de la propia Windows — más **comportamientos de tapa personalizados que Windows no ofrece en absoluto**: ciclar modos, modo fijo, ejecutar un comando o la ausente acción nativa de *apagar pantalla*.
- **Automatización por aplicación** (opt-in): reglas como «game.exe en foco → Max» con un contrato deliberadamente estricto — solo transiciones de foco, nunca se impone entre ellas, cualquier elección manual gana al instante, y al salir la app del foco se restaura el modo anterior.
- **Sincronización del ahorro de energía** — Eco activa el ahorro de energía del sistema de Windows 11, Max lo desactiva, Normal no lo toca; se aplica exactamente una vez por cambio, nunca se impone contra el usuario.

**Forense de suspensión y batería**

- **Medición del consumo en suspensión** en milivatios-hora con un journal append-only, forense de fuentes de activación desde el registro de eventos Power-Troubleshooter y estadística honesta que considera la cuantización del contador de capacidad — una sesión sin caída medida se reporta como *sin caída medida*, no como prueba de consumo cero.
- **Diario de uso activo de batería** — sesiones desde desconectar el cargador hasta volver a conectarlo con tiempo total/activo/de suspensión/no observado, contexto por minuto de vatios, brillo, CPU, aplicación en primer plano y modo de energía, y tasas ponderadas de descarga activa. La atribución de capacidad es deliberadamente conservadora: los huecos de cobertura y las cadenas de minutos que cruzan suspensión se excluyen en lugar de convertirse en mediciones falsas de vatios por aplicación o modo.
- **Guardián de suspensión** — escala opcionalmente la suspensión larga desatendida a hibernación: temporizadores de activación de un solo uso al entrar en suspensión, veto por presencia del usuario, supresión del ciclo desastroso «suspensión → activación → hibernación → activación», restauración exacta de la política `RTCWAKE` original al desactivarse por completo.
- **Correcciones de un clic** — activar hibernación, alternar inicio rápido, `PlatformAoAcOverride` donde realmente aplica — cada una con detección de capacidades de la máquina, un consentimiento UAC interactivo y rollback exacto de ese ajuste concreto. Los límites de hardware (consumo con la máquina apagada, carga solo a 12 V) se *explican en la UI* en lugar de presentarse como corregibles.

**Cuidado del hardware del MiniBook X** — un servicio opcional de consentimiento estricto

- **Telemetría en vivo de la máquina** — porcentaje/salud/desgaste/ciclos de batería, vatios de carga-descarga, carga/frecuencia/temperatura de CPU, potencia del paquete, RPM y ciclo de trabajo del ventilador — en el panel y en la vista general de ajustes.
- **Límites de potencia RAPL y políticas de ventilador** a través de un protocolo IPC de lista blanca versionado hacia un servicio privilegiado que solo carga módulos PawnIO fijados por hash y verificados por firma. Captura de línea base antes de escribir, verificación por relectura, rechazo ante escritores ajenos y retorno probado a valores de fábrica — impuesto en el código; qué cubre exactamente la «validación», en la [sección del servicio](#servicio-de-control-de-hardware-arquitectura-de-la-ronda-9-despliegue-endurecido-de-la-ronda-11) y en [`docs/HW_VALIDATION_VERDICT.md`](docs/HW_VALIDATION_VERDICT.md).
- **Centro de controladores** — análisis de salud de dispositivos con explicaciones de códigos de problema, evaluación de riesgo del controlador gráfico y dos vías de descarga validadas (Microsoft Update Catalog con verificación SHA-256; paquete de controladores de fábrica mediante el portal propio del fabricante por número de serie). Las descargas se verifican antes de cualquier decisión de instalación; la instalación es un paso separado y explícitamente consentido.
- **Perfil de pantalla a 60 Hz experimental** — usa los timings de fábrica del panel y exige que el panel interno sea la única pantalla activa. Un proceso independiente gestiona la prueba de 15 segundos e intenta restaurar 50 Hz al agotarse el tiempo. Detalles y límites honestos en la [sección de pantalla](#perfil-de-frecuencia-de-pantalla-experimental-windows-chuwi-minibook-x).

**Calidad cotidiana**

- **Controles rápidos del sistema en el panel** — interruptores de Wi-Fi/Bluetooth, controles deslizantes de brillo y volumen; cada fila solo aparece cuando la capacidad existe realmente en la máquina.
- **Teclas de acceso rápido globales** — grabación pulsando la combinación, detección de conflictos tanto con duplicados internos como con combinaciones de otras apps; cada asignación empieza vacía.
- **Interfaz en ruso e inglés** con detección automática del idioma del sistema.
- **Accesibilidad para lectores de pantalla por diseño** — el widget expone su árbol completo de controles mediante accesskit, y cada función del panel y los ajustes está duplicada en el menú nativo de bandeja, que Windows renderiza de forma accesible por sí mismo.
- **Compañero de ThrottleStop** — configura una copia de ThrottleStop *ya instalada por el usuario* para inicio invisible. Nunca se descarga ni se distribuye, una elevación UAC consentida por ejecución.
- **Iconos generados proceduralmente** — no hay recursos gráficos de terceros en el producto en absoluto.
- **Pequeña y silenciosa** — un único ejecutable, build de release optimizado en tamaño, CPU en reposo medida en cero, diagnóstico append-only de kilobytes.

Todo lo anterior está presente en la build actual. Los mecanismos exactos, las pruebas negativas y la cadena de mediciones están en las secciones de profundidad más abajo y en `AGENT_LOG.md`: este proyecto trata la palabra «verificado» como una afirmación que exige recibos.

## Descarga e instalación (Windows)

Las releases se distribuyen como instalador [Inno Setup](https://jrsoftware.org/), p. ej. `minibook-toolkit-0.19.0-setup.exe`. La instalación es solo para el usuario actual — sin derechos de administrador ni avisos UAC:

- archivos en `%LOCALAPPDATA%\Programs\minibook-toolkit`,
- acceso directo del menú Inicio en `Programs\MiniBook Toolkit`,
- el registro de desinstalación por usuario habitual («Aplicaciones instaladas» en la configuración de Windows).

El instalador deliberadamente **no** crea inicio automático: MiniBook Toolkit gestiona su propia clave `Run` desde la ventana de ajustes (activada por defecto, autorreparable), así que la decisión permanece en un interruptor visible para el usuario en lugar de un paso oculto del instalador.

**Advertencia de SmartScreen.** Los binarios no están firmados con código (no hay certificado — proyecto de presupuesto cero), así que Windows SmartScreen y algunos navegadores muestran una advertencia en la primera descarga/ejecución («Windows protegió su PC» / «editor desconocido»). Esto es esperable en software sin firmar y no una señal de manipulación: verifique el SHA-256 publicado con la release, o compile desde el código fuente — la compilación solo necesita rustup y binutils de MinGW, véase más abajo. La firma podría llegar si el proyecto obtiene alguna vez un certificado.

**Límite de Smart App Control.** En sistemas donde Windows Smart App Control está en modo de aplicación, los ejecutables sin firmar y desconocidos pueden bloquearse por completo en lugar de mostrar solo una advertencia. Esto afecta tanto al instalador como a los scripts de compilación de Rust recién generados en una máquina de desarrollo. No existe una excepción compatible por aplicación; hasta que el proyecto obtenga una firma de confianza, esos sistemas pueden rechazar la release por completo. Es una limitación conocida de distribución: el instalador no intenta eludir la protección.

La automatización silenciosa está soportada con los interruptores habituales de Inno Setup (`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART`). Si MiniBook Toolkit está en ejecución durante la instalación, actualización o desinstalación, el instalador primero termina exactamente los procesos que pertenecen a su propia instalación — un cierre elegante es imposible porque la app redefine el cierre de ventana como retorno a la bandeja, y una terminación segura porque las escrituras de archivos de la app son atómicas/volcadas a disco y las secuencias de configuración de energía interrumpidas se restauran mediante copias de seguridad persistentes. Una segunda copia de MiniBook Toolkit en otro lugar de la máquina nunca se toca. La desinstalación interactiva pregunta si también eliminar la configuración; la respuesta por defecto (No) conserva `%APPDATA%\minibook-toolkit\config.toml` incluyendo las copias de seguridad de fallos de la configuración original de energía. Para un sistema totalmente restaurado, antes de desinstalar desactive primero las funciones persistentes dentro de MiniBook Toolkit — ponga ambos umbrales del guardián de suspensión en cero para que la copia de seguridad de RTCWAKE se restaure, y elimine el perfil de frecuencia de pantalla si estaba instalado (el override EDID vive en el registro y sobrevive a la eliminación del programa); el desinstalador no puede ejecutar estos pasos de convergencia a nivel de aplicación después de que el programa se haya eliminado.

## Actualización desde power-mode 0.10.x

MiniBook Toolkit es el mismo producto clean-room bajo su nombre de la ronda 11, y el instalador conserva deliberadamente el AppId de Windows anterior, así que Windows trata el cambio de marca como una única cadena de actualización/desinstalación en lugar de dos aplicaciones. Los archivos nuevos se instalan en `%LOCALAPPDATA%\Programs\minibook-toolkit`; tras una instalación correcta, el instalador elimina los ejecutables, archivos de desinstalación y accesos directos del menú Inicio del anterior `%LOCALAPPDATA%\Programs\power-mode`, sin tocar archivos de usuario ajenos.

La migración de datos no tiene pérdidas y es segura ante fallos, en lugar de renombrar la única copia del usuario. En el primer inicio, el árbol `%APPDATA%\power-mode` se fusiona en `%APPDATA%\minibook-toolkit`:

- los archivos de destino existentes siempre ganan — la migración nunca sobrescribe estado más reciente;
- los directorios se fusionan recursivamente, los archivos de origen copiados solo se eliminan después de que los bytes de destino se hayan volcado a disco y verificado;
- los supervivientes de colisiones permanecen en el árbol anterior en lugar de ser destruidos silenciosamente;
- los archivos de estado conservan nombres y bytes literalmente; el único renombrado intencional es `power-mode.log` → `minibook-toolkit.log`;
- el valor de inicio automático `PowerMode` de HKCU se convierte en `MiniBookToolkit` después de escribir el nuevo valor;
- los tres planes de energía de Windows se renombran in situ a `MiniBook Toolkit Eco/Normal/Max` conservando GUIDs, claves de copias de seguridad y todo el contenido de configuración.

Un usuario que migra es una actualización, no un primer inicio: el asistente de incorporación se suprime automáticamente cuando se migró estado anterior.

El servicio de hardware opcional no puede migrar silenciosamente porque la gestión de servicios requiere legítimamente elevación. Ajustes → Hardware detecta el registro huérfano `power-mode-hw` y ofrece un botón explícito de migración/reparación. El despliegue detiene/elimina el registro anterior, migra el estado del servicio `%ProgramData%\power-mode` con las mismas reglas de fusión de árboles e instala el servicio endurecido de la ronda 11. Su ejecutable SCM es una copia en staging en `%ProgramData%\minibook-toolkit\bin\minibook-toolkit-hw.exe`, nunca la copia de instalación de la app escribible por el usuario.

## Cómo funcionan los modos

### Windows

El cambio de modos no usa controladores, servicios, MSRs ni derechos de administrador. (Rutas separadas, explícitamente iniciadas por el usuario, de corrección de suspensión y repetición de diagnóstico pueden solicitar un consentimiento UAC normal; el cambio de modos ordinario, nunca.) En el primer arranque, la app duplica idempotentemente el plan «Equilibrado» de fábrica tres veces:

- `MiniBook Toolkit Eco`
- `MiniBook Toolkit Normal`
- `MiniBook Toolkit Max`

`Normal` permanece como clon de Equilibrado y sirve como perfil de rollback/referencia. Eco y Max se ajustan mediante configuraciones documentadas de `powercfg`. En particular, Eco desactiva el boost del procesador (`PERFBOOSTMODE = 0`), mientras Max activa boost agresivo (`PERFBOOSTMODE = 2`). Se escriben tanto las ramas de CA como de batería. Estas escrituras de contenido del plan solo se ejecutan cuando el plan falta o su GUID no coincide con el GUID de la configuración de MiniBook Toolkit; el inicio normal y el cambio de plan normal no las reescriben.

Windows tiene dos controles de energía relacionados pero distintos:

1. el plan de energía activo clásico y
2. el overlay moderno **Modo de energía** de Windows 11 en Configuración → Sistema → Energía y batería.

Un cambio de modo actualiza ambos. El plan clásico se activa dentro del proceso mediante `PowerSetActiveScheme` de `powrprof.dll` (con un fallback oculto de `powercfg /setactive`), y el overlay se escribe mediante `PowerSetUserConfiguredACPowerMode` y `PowerSetUserConfiguredDCPowerMode` para que el comportamiento con CA y batería permanezca consistente:

| MiniBook Toolkit | plan clásico | overlay de Windows 11 |
|---|---|---|
| Eco | `MiniBook Toolkit Eco` | Máximo ahorro de energía (`961cc777-2547-4f9d-8174-7d86181b8a7a`) |
| Normal | `MiniBook Toolkit Normal` | Equilibrado (`00000000-0000-0000-0000-000000000000`) |
| Max | `MiniBook Toolkit Max` | Máximo rendimiento (`ded574b5-45a0-4f42-8737-46345c09c238`) |

Los puntos de entrada de `powrprof` se resuelven en tiempo de ejecución mediante `LoadLibraryA`/`GetProcAddress`; no se usan controladores, servicios, MSRs, elevación de privilegios, dependencia de `windows-sys` ni código de Microsoft empaquetado. La ejecución del cambio se descarga a un hilo de trabajo de corta duración, así que la bandeja y el widget permanecen receptivos mientras el servicio de energía de Windows procesa la llamada. Los subprocesos de consola restantes (`powercfg`, shells de hooks) se lanzan con el flag Win32 `CREATE_NO_WINDOW`, sin parpadeos de ventanas de consola desde el proceso GUI.

Las mediciones de verificación específicas de la máquina están en [`AGENT_LOG.md`](AGENT_LOG.md).

### Modo agente y «mantener pantalla activa» (Windows)

Los dos interruptores son ortogonales a los tres modos de energía y entre sí. Ambos se almacenan en la configuración y se reaplican en cada inicio de la app.

**Modo agente** combina dos mecanismos:

1. `SetThreadExecutionState` con `ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_AWAYMODE_REQUIRED`, aplicado en el hilo de UI de larga duración de la app. El execution-state es un estado de hilo, así que aplicarlo desde uno de los hilos de trabajo de corta duración perdería silenciosamente la aserción al terminar el hilo; la colocación es deliberada para la vida del proceso. La aserción es dinámica: Windows la limpia automáticamente al salir el proceso, incluso en un fallo, así que nada puede filtrarse. `ES_SYSTEM_REQUIRED` evita la suspensión por inactividad. El modo away es una semántica de mejor esfuerzo para la suspensión iniciada externamente (pantalla apagada, sistema funcionando); no puede verificarse remotamente y está documentado como tal.
2. Escrituras persistentes `LIDACTION = 0` («no hacer nada») en el subgrupo de energía oculto `SUB_BUTTONS`, porque el cierre de tapa es un botón de hardware que el execution-state no puede interceptar. Los valores se escriben para CA y batería en los tres planes `MiniBook Toolkit *` — el comportamiento sobrevive a los cambios de modo — más en un plan activo ajeno si hay uno en uso. Antes de la primera escritura, los valores originales por plan se capturan en la configuración (`windows.lid_backup` — desde la versión 2 del esquema una única tabla compartida con los comportamientos de tapa personalizados); desactivar el interruptor los escribe de vuelta y limpia la copia de seguridad. Las entradas de copia de seguridad nunca se sobrescriben después de la captura, así que un fallo en cualquier punto de la secuencia no puede confundir los propios ceros de la app con datos del usuario; la convergencia de inicio completa o reaplica el estado descrito por la configuración. Las escrituras pasan por `powercfg` en hilos de trabajo con `CREATE_NO_WINDOW`, y el plan activo se reactiva después para que el cambio tenga efecto inmediato.

**Mantener pantalla activa** es puramente `SetThreadExecutionState` con `ES_DISPLAY_REQUIRED` añadido (más `ES_SYSTEM_REQUIRED`, porque una máquina dormida no puede mantener la pantalla encendida). No se escriben configuraciones de energía persistentes, así que no hay nada que restaurar.

**Apagar pantalla ahora** transmite `WM_SYSCOMMAND`/`SC_MONITORPOWER` con lparam 2 — el apagado inmediato documentado de la pantalla — sin dormir el sistema.

La máquina de validación es S3 clásico (`Standby (S3)`); `Standby (S0 Low Power Idle)` no está soportado por su firmware, así que la semántica de Modern Standby no aplica. La cadena de validación de comportamiento (experimentos de timeout de inactividad de pantalla con monitoreo de notificaciones power-setting) está registrada en `AGENT_LOG.md`.

### Acción del botón de encendido (Windows)

La ventana de ajustes controla lo que Windows hace al pulsar el botón físico de encendido (`PBUTTONACTION` en el subgrupo oculto `SUB_BUTTONS`): **Predeterminado del sistema**, **No hacer nada** (0), **Suspender** (1), **Hibernar** (2), **Apagar** (3) o **Apagar pantalla** (4) — el rango documentado completo 0–4, demostrado escribible en la máquina de validación. CA y batería se controlan **independientemente por rama**, reflejando la granularidad de las propias opciones de energía de Windows; la acción de cada rama se escribe en los tres planes `MiniBook Toolkit *`, así que el comportamiento sobrevive a los cambios de modo, y el plan activo se reactiva para efecto inmediato.

El espacio de usuario no puede interceptar la pulsación en sí; el producto solo controla la acción documentada del gestor de energía que la sigue. El comportamiento de multipulsación o patrón de pulsaciones es imposible en Windows, y la pulsación larga sigue siendo un force-off de firmware/EC independientemente de la configuración. Una acción personalizada de la app al pulsar el botón de encendido fue diseñada y evaluada experimentalmente en la ronda 7 («acción del sistema = apagar pantalla, la app captura la transición de estado de pantalla y ejecuta un comportamiento personalizado en su lugar») y es **irrealizable**: las notificaciones `GUID_CONSOLE_DISPLAY_STATE` no se entregaron ni a ventanas message-only ni top-level en seis variantes del experimento, incluso cuando el estado de energía de la pantalla cambiaba visiblemente, y las consultas complementarias `NtPowerInformation` del estado de pantalla devuelven `STATUS_INVALID_PARAMETER` en Windows 11 actual — la prueba negativa completa está en `AGENT_LOG.md`, y el código fuente de la sonda (`examples/displaystate_probe.rs`) se conserva en el repositorio como documentación del experimento.

`Predeterminado del sistema` no es un índice fijo: es el estado de restauración/no gestionado. Antes de la primera escritura gestionada, los valores originales de CA/batería por plan se capturan en `windows.power_button_backup` de la configuración (nunca sobrescritos tras la captura), y elegir Predeterminado del sistema los escribe de vuelta. La copia de seguridad solo se limpia tras una restauración correcta, y la convergencia de inicio completa una restauración interrumpida — la misma coreografía segura ante fallos que el manejo de tapa del modo agente. Los planes cuyos originales no son legibles nunca se escriben.

### Acción de cierre de tapa (Windows)

Dos capas independientes, ambas configurables en la ventana de ajustes:

**Acción nativa de tapa** (`LIDACTION`, mismo subgrupo oculto `SUB_BUTTONS`): Predeterminado del sistema, No hacer nada (0), Suspender (1), Hibernar (2) o Apagar (3), de nuevo con ramas CA/batería independientes escritas en los tres planes de MiniBook Toolkit. Deliberadamente **no hay opción de apagar pantalla** aquí: `powercfg` rechaza el índice 4 para la tapa como malformado en Windows 11 26H2 (medido) — use el comportamiento personalizado de abajo para eso.

**Comportamiento de tapa personalizado** — lo que Windows no puede hacer en absoluto, implementado en espacio de usuario sobre la notificación documentada `GUID_LIDSWITCH_STATE_CHANGE` (registro probado al inicio; los eventos físicos de tapa siguen la semántica documentada):

- **No hacer nada** — un no-op explícito por completitud;
- **Ciclar modos de energía** — cada cierre de tapa avanza Eco → Normal → Max;
- **Cambiar a modo** — el cierre de tapa siempre elige un modo configurado;
- **Ejecutar comando** — el cierre de tapa ejecuta un comando shell personalizado (`CREATE_NO_WINDOW`, como los hooks);
- **Apagar pantalla** — la acción nativa ausente, mediante la transmisión documentada `SC_MONITORPOWER`.

Cualquier comportamiento personalizado activo fuerza la acción nativa de tapa a «No hacer nada» en cada plan gestionado para que nunca se acumulen; los originales se capturan primero en la tabla combinada `windows.lid_backup` y se restauran al desactivar la gestión — la misma tabla de copias de seguridad que usa el modo agente, así que ambas protecciones coexisten y restauran limpiamente. Los comportamientos personalizados solo funcionan mientras MiniBook Toolkit está en ejecución (son funciones de espacio de usuario, honestamente presentadas como tales en el texto de ajustes).

### Guardián de suspensión/batería (Windows)

La ronda 8 añade una función detectable de consumo de batería en suspensión. Sondea las capacidades de la plataforma (`powercfg /a`, estado de hibernación, inicio rápido, presencia de batería y configuraciones de energía relevantes) y nunca fija en código una revisión o modelo de MiniBook. El mismo código distingue máquinas S3 clásicas y máquinas con S0 Low Power Idle/Modern Standby; las filas de corrección solo se muestran cuando sus requisitos realmente aplican.

**Medición del consumo.** Una ventana top-level oculta de power-broadcast registra los extremos de suspensión/reanudación sincrónicamente en JSON Lines append-only en `sleep-journal.jsonl` en el directorio de configuración. El registro de suspensión se vuelca a disco antes de que la máquina pueda congelarse. Los extremos de batería usan la capacidad del kernel en mWh en lugar de porcentajes enteros. El evento EventID 1 de Power-Troubleshooter se importa como historia forense porque un solo evento contiene ambos extremos más el propietario de la activación; las líneas/eventos malformados se cuentan y aíslan en lugar de adivinarse. El consumo rodante se pondera por duración/energía, las sesiones con alimentación de CA y con carga se excluyen de los promedios de consumo en batería, las sesiones de clase hibernación se excluyen de la estadística de consumo S3, y `NoMeasuredDrop` nunca se presenta como prueba de consumo cero porque el registro de capacidad está cuantizado.

**Escalación.** `hibernate_after_sleep_minutes_ac` y `hibernate_after_sleep_minutes_dc` son configurables independientemente; cero significa «nunca». Los valores por defecto son 0 en CA y 120 minutos en batería. Cuando MiniBook Toolkit está en ejecución y observa `PBT_APMSUSPEND`, arma sincrónicamente un temporizador de activación de un solo uso local al proceso para el plazo configurado, y luego escribe el registro durable del journal. Tras la reanudación espera una corta ventana de gracia, correlaciona el evento de Power-Troubleshooter, usa evidencia directa del hilo waiter cuando está disponible, e hiberna solo cuando el plazo expiró sin presencia. Cualquier broadcast de retorno del usuario o entrada de teclado/ratón cerca/después de la activación cancela la escalada. Una activación desde hibernación sin entrada del usuario re-hiberna como `preserve_hibernate_intent`, porque el modo usuario no puede saber si al armar la entrada será a S3 o S4; el propio armado de hibernación del guardián suprime el rearmado una vez, evitando el ciclo «suspensión → activación → hibernación → activación». Cada decisión se registra con claves action/reason estables legibles por máquina.

Windows solo permite temporizadores de activación de proceso según el ajuste `RTCWAKE` del plan activo (`0` desactivado, `1` activado, `2` solo temporizadores importantes; los temporizadores normales de app necesitan `1`). Cuando el guardián está activado, MiniBook Toolkit primero captura los valores originales de CA/batería por plan, escribe los necesarios y converge secuencias caídas/interrumpidas al inicio. Cuando está completamente desactivado (ambos umbrales en cero), la copia de seguridad se restaura y solo se limpia tras el éxito; las copias de seguridad nunca se sobrescriben con estado más reciente perteneciente a MiniBook Toolkit.

**Límite de trabajo activo.** No existe una API documentada de Windows sin privilegios que enumere las solicitudes de disponibilidad de energía de otras aplicaciones. `powercfg /requests` requería derechos de administrador en la máquina de validación, y parsear su texto localizado sería frágil; las alternativas nativas no documentadas son inapropiadas para una decisión crítica de seguridad del usuario. Por tanto, el guardián usa deliberadamente la presencia del usuario como único veto automático en lugar de fingir que sabe si una descarga o tarea en segundo plano importa. La hibernación preserva la sesión de aplicaciones, pero las transferencias de red y los cálculos no continúan durante la hibernación; los usuarios de tareas desatendidas deberían mantener el umbral correspondiente en cero. Este compromiso es explícito en lugar de ocultarse tras un falso detector de actividad.

**Forense e informes.** El desplegable resume el consumo medio, el estado/recuento de activaciones del guardián y una estimación de ahorro explícitamente contrafactual; los ajustes muestran sesiones recientes más el texto de diagnóstico crudo de `powercfg /lastwake`, `/waketimers` y `/devicequery wake_armed`, etiquetado como salida de Windows. El botón de informe detallado primero intenta `powercfg /sleepstudy` y el rastreo de cinco segundos de `powercfg /energy` sin elevación. Sleep Study solo se omite cuando la sonda de capacidades demuestra positivamente que S0 Low Power Idle no está disponible; una sonda desconocida no se reetiqueta como no soportada, así que el informe de solo lectura lo intenta igualmente. Si la generación del informe falla, MiniBook Toolkit pregunta mediante un aviso UAC normal y lo reintenta mediante una operación auxiliar cerrada en el mismo ejecutable. Las rutas de salida de informes están fijadas bajo el directorio `reports` de configuración en lugar de controladas por quien llama, los HTML correctos se abren en el navegador por defecto, y un Sleep Study no soportado se reporta como no soportado en lugar de falsificarse.

**Corrección de un clic.** La hibernación puede activarse si está desactivada; el inicio rápido puede alternarse en ambas direcciones; `PlatformAoAcOverride=0` solo se ofrece en máquinas con S0 Low Power Idle sin S3 clásico. Cada corrección que cambia estado lee el estado original, lo persiste en la configuración, pide un consentimiento UAC interactivo, ejecuta la operación cerrada en una copia de corta duración del mismo ejecutable y relee el resultado. El rollback restaura exactamente el estado original de ese control de corrección concreto — incluyendo la ausencia original del valor de registro AoAc — y nunca recaptura la propia escritura de MiniBook Toolkit como original del usuario. La disponibilidad de hibernación y el DWORD de inicio rápido están relacionados pero se escriben independientemente; el rollback no es una instantánea de toda la máquina de ajustes dependientes no relacionados. Cuando la política documentada de Microsoft `Require use of fast startup` está activada administrativamente, la fila muestra ese override y no ofrece una escritura local inútil de desactivación; un rollback existente aún puede restaurar el DWORD local guardado. El propio MiniBook Toolkit permanece sin privilegios en todo lo demás.

**Límites de hardware.** El consumo de batería con la máquina completamente apagada y el comportamiento de carga solo a 12 V son propiedades de hardware/plataforma. MiniBook Toolkit puede medirlos y explicarlos honestamente; no son corregibles por software, y la UI lo dice en lugar de insinuar lo contrario.

### Compañero de ThrottleStop (Windows)

ThrottleStop es una utilidad freeware separada de TechPowerUp. No es open source, así que este repositorio MIT clean-room nunca la descarga, empaqueta, copia ni reinventa. Lo que MiniBook Toolkit ofrece es configuración de una instalación que el usuario ya tiene: bandeja → Ajustes → **Configurar ThrottleStop para inicio invisible** establece las opciones «Start minimized» y «Minimize on close» en el propio `ThrottleStop.ini` del usuario, así que los inicios posteriores no muestran ni ventana ni botón en la barra de tareas — solo el icono de bandeja — y cerrar la ventana minimiza en lugar de salir.

Hechos y límites:

- Las opciones viven en el bit `0x80` («Start minimized») y el bit `0x800` («Minimize on close") de las máscaras hexadecimales `Options1..Options4` en `ThrottleStop.ini`. Este mapeo está verificado solo contra **ThrottleStop 9.7**, estática y conductualmente (evidencia de validación en `AGENT_LOG.md`); las constantes están parametrizadas en `src/throttlestop.rs` para que una futura versión de ThrottleStop pueda revalidarse y ajustarse.
- ThrottleStop reescribe su ini al salir, así que editar el archivo mientras se ejecuta no es fiable. El compañero por tanto ejecuta un ciclo de parada → parche → reinicio y guarda una copia de seguridad adyacente de la ini previa al parche. Cuando los bits ya son correctos, el archivo no se reescribe (`changed=false`), pero el reinicio ocurre igualmente para un estado final uniforme.
- ThrottleStop normalmente se ejecuta **elevado**. El proceso normal de MiniBook Toolkit no puede detenerlo ni reiniciarlo de forma fiable, así que la operación se delega a una copia de corta duración del mismo binario de MiniBook Toolkit lanzada con ShellExecute `runas` — un consentimiento UAC interactivo por ejecución, sin bypass de UAC, sin servicio, sin manipulación de tokens. El propio MiniBook Toolkit no necesita elevación para nada más.
- La detección escanea el layout de paquetes winget por usuario (`%LOCALAPPDATA%\Microsoft\WinGet\Packages\TechPowerUp.ThrottleStop_*`); otras ubicaciones de instalación pueden indicarse explícitamente mediante `windows.throttlestop_path` en la configuración.
- No distribuya `ThrottleStop.exe` ni sus archivos de controlador dentro de este repositorio o sus artefactos de release.

### Sincronización del ahorro de energía (Windows)

Windows 11 tiene un **ahorro de energía** del sistema (la baldosa de configuración rápida, sucesor del ahorro de batería), independiente tanto del plan clásico como del overlay de modo de energía. MiniBook Toolkit lo sincroniza con los tres modos: cambiar a **Eco activa el ahorro de energía**, cambiar a **Max lo desactiva**, y **Normal no lo gestiona en absoluto**. La preferencia es configurable por modo (`[modes.eco]`/`[modes.normal]`/`[modes.max]`, `es_preference = "on" | "off" | "none"`).

Semántica y límites, honestamente:

- La preferencia se aplica **exactamente una vez por cambio de modo exitoso**. No hay bucle de imposición continua: un cambio manual posterior del ahorro de energía por el usuario nunca se sobrescribe hasta el siguiente cambio de modo. MiniBook Toolkit no lucha contra el usuario.
- Cuando la política de grupo documentada de Microsoft «Enable Energy Saver to Always Be On» (`HKLM\Software\Policies\Microsoft\Power\EnergySaver`, `EnableEnergySaver`) está en vigor, la escritura se omite deliberadamente y el hecho se registra, porque las escrituras de usuario bajo esa política carecen de sentido.
- Cada aplicación se registra con el estado anterior releído por tres canales independientes, así que el registro muestra lo que el sistema realmente hizo, no lo que la escritura esperaba.

La ruta de escritura usa la publicación de estado de Windows Notification Facility **no documentada** (`ntdll!RtlPublishWnfStateData` con el nombre de estado `0x41C6013DA3BC3075`, payload u32 LE 1 = activado / 2 = desactivado) — el mismo mecanismo que ejecuta la baldosa de configuración rápida de Windows, y el mismo hecho de interoperabilidad del que depende en campo la aplicación de producción G-Helper. No se copió código de terceros; el nombre de estado y la codificación del payload son hechos de interoperabilidad del sistema. Como la API no está documentada, puede cambiar en una build futura de Windows; el modo de fallo es benigno (NTSTATUS distinto de cero registrado, todas las demás funciones intactas). Los canales de lectura y el análisis de riesgo completo están documentados en `src/energysaver.rs` y `AGENT_LOG.md`.

Linux no tiene superficie de ahorro de energía del sistema; la preferencia se parsea pero es inerte allí.

### Perfil de frecuencia de pantalla (experimental, Windows, CHUWI MiniBook X)

El panel del MiniBook X se entrega con una configuración de fábrica de 50 Hz. Ajustes → Pantalla ofrecen un perfil opcional de 60 Hz construido estrictamente con los **propios timings de fábrica del panel** (1200×1920 dentro de 1272×2174 totales, relojeados a 50 y 60 Hz) — los timings ajenos o calculados nunca se ofrecen, después de que el panel de esta máquina mostrara bandas visibles en un modo calculado «exacto» durante el desarrollo.

El procedimiento está deliberadamente cerrado:

1. **La idoneidad se comprueba en vivo.** La página lee la topología de pantalla activa mediante la API documentada `QueryDisplayConfig` y exige el panel de fábrica del CHUWI MiniBook X (U300) como **única** ruta activa — los controles de instalación y prueba están desactivados mientras una segunda pantalla esté duplicada o extendida, mientras la ruta de recuperación Remove permanece disponible para que un usuario en un monitor externo siempre pueda volver a fábrica.
2. **La instalación es una acción explícita de dos clics** mediante una copia de corta duración del mismo binario con consentimiento UAC. Escribe exactamente un bloque `EDID_OVERRIDE` bajo la instancia propia del panel, se niega si ya existe cualquier override allí, reinicia el adaptador gráfico, y luego reverifica los bytes escritos — haciendo rollback del propio override si la verificación falla. El reinicio del controlador apaga momentáneamente **todas** las pantallas conectadas.
3. **Try 60 Hz** cierra Toolkit tras la confirmación. Mantenga solo la pantalla interna activa. Un cuadro de diálogo de Windows independiente le da 15 segundos para decidir. Si la imagen es inestable, elija **Revert to 50 Hz**. Sin respuesta, el proceso de protección intenta restaurar 50 Hz. **This session only** no establece preferencia de inicio, aunque Windows puede recordar el modo. **After reboots too** pide a Toolkit restaurar 60 Hz al iniciar; la restauración al iniciar sesión requiere inicio automático. Toolkit se reabre automáticamente.
4. **Remove the Toolkit profile** comprueba el diseño del registro y los dos primeros descriptores de timing contra perfiles conocidos de Toolkit, no todo el EDID. Elimina un override reconocido y solicita un reinicio del controlador. Para volver a 50 Hz, use primero **Return to stock 50 Hz**.

Límites honestos: el override EDID **sobrevive reinicios y la eliminación del programa** hasta que se elimine desde Ajustes → Pantalla; elimínelo antes de desinstalar si quiere un sistema completamente de fábrica. Los modos de pantalla son territorio de firmware/controlador, y ningún resultado está garantizado — si el panel muestra bandas o parpadeo a 60 Hz, vuelva a 50 Hz, elimine el perfil, y si la imagen aún se ve mal, realice un apagado completo (Shift + Apagar tras guardar el trabajo). El resto está en la lista de limitaciones.

### Linux

El backend invoca `powerprofilesctl`:

- Eco → `power-saver`
- Normal → `balanced`
- Max → `performance`

La dependencia de ejecución es `power-profiles-daemon` / `powerprofilesctl`.

## Tecnologías

- Rust, edición 2021
- `tray-icon` / `muda` para bandeja multiplataforma
- `eframe` / `egui` con renderizador `glow` para el widget flotante
- `dirs` y `toml` para configuración apropiada a la plataforma
- `winreg` solo en Windows para la clave Run por usuario y acceso de registro de solo lectura/corrección
- FFI Win32 `powrprof` vinculado en tiempo de ejecución en Windows para activación de planes y overlay; implementado mediante FFI de `std`/`core` sin crates adicionales

El perfil de release usa `opt-level = "z"`, LTO thin, una unidad de codegen, `panic = "abort"` y strip de símbolos. El tamaño importa más que la velocidad máxima de renderizado de UI, porque la app es dirigida por eventos y computacionalmente trivial.

## Compilación

### Requisitos en Windows

El proyecto apunta a `stable-x86_64-pc-windows-gnu` y **no necesita Visual Studio**.
Sin embargo, necesita un conjunto suficientemente completo de binutils de MinGW
en el `PATH`, y ese es un requisito real y fácil de pasar por alto:

1. Instale rustup con la toolchain GNU:

   ```powershell
   rustup install stable-x86_64-pc-windows-gnu
   ```

2. **El directorio MinGW autocontenido de rustup por sí solo no basta.**
   Tiene `dlltool.exe`, `ld.exe` y `gcc`, pero **no tiene `as.exe`**. `dlltool`
   invoca el ensamblador en tiempo de ejecución al generar bibliotecas de
   importación de `windows_x86_64_gnu`, así que el paso de enlazado falla en
   una máquina limpia con el error `dlltool ... CreateProcess`. Se necesita una
   instalación completa de binutils — la fuente canónica: el paquete MSYS2
   `mingw-w64-x86_64-binutils`.

   O bien instale [MSYS2](https://www.msys2.org/) y ejecute
   `pacman -S mingw-w64-x86_64-binutils` (su `C:\msys64\mingw64\bin` contiene
   entonces todo lo necesario), **o** use el script del repositorio, que descarga
   los mismos paquetes directamente desde `repo.msys2.org` sin instalar MSYS2
   y los extrae en el ignorado por git `target\tools\`:

   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\setup-windows-build.ps1
   ```

   El script usa solo el `tar.exe` integrado en Windows (que lee paquetes pacman
   comprimidos con zstd) y cachea los paquetes descargados, así que las ejecuciones
   repetidas son baratas. Es exactamente la configuración usada en la máquina de
   desarrollo; las versiones exactas de paquetes y el análisis de dependencias de
   DLL de tiempo de ejecución están registrados en `AGENT_LOG.md`. El script también
   compila un pequeño preprocesador passthrough (`scripts/rcpp-shim.rs`), necesario
   para que GNU `windres` en una máquina sin compilador de C pueda incrustar el
   recurso de versión de Windows (propiedades de archivo → Detalles); sin él la
   compilación también tiene éxito, solo que sin metadatos de versión.

3. Compile con cargo y binutils en el `PATH`:

   ```powershell
   $env:PATH = "$PWD\target\tools\rcpp-shim;" +
     "$env:USERPROFILE\.cargo\bin;" +
     "$PWD\target\tools\msys2-binutils\extracted\mingw64\bin;" +
     $env:PATH
   cargo build --release
   ```

   Con una instalación completa de MSYS2 use `C:\msys64\mingw64\bin` en lugar de
   la ruta `target\tools\...`. Cualquier shell que ya resuelva `as.exe`/`dlltool.exe`
   no necesita más que:

   ```powershell
   cargo build --release
   ```

Ejecutable único:

```text
target\release\minibook-toolkit.exe
```

### Verificación de compilación en Linux

```bash
rustup target add x86_64-unknown-linux-gnu
cargo check --target x86_64-unknown-linux-gnu
```

Las compilaciones GUI nativas de Linux pueden requerir además las bibliotecas de desarrollo del sistema que necesita la pila de plataforma. El crate elige el backend de bandeja KSNI en Rust puro, así que las bibliotecas de desarrollo de GTK no son requeridas por el propio `tray-icon`.

## Ejecución

```powershell
.\target\release\minibook-toolkit.exe
```

La app es un proceso de bandeja. No necesita terminal ni derechos de administrador elevados.

## Pruebas y generación de recursos

```powershell
cargo test
cargo run --release --example generate_icons
```

El ejemplo regenera los archivos PNG en `assets/` desde la misma geometría vectorial usada en tiempo de ejecución.

## Configuración

La ruta de configuración por defecto sigue la convención de la plataforma. En Windows normalmente:

```text
%APPDATA%\minibook-toolkit\config.toml
```

Ejemplo:

```toml
schema_version = 8
autostart = true
show_widget = false
widget_always_on_top = false
widget_x = 120.0
widget_y = 80.0
agent_mode = false
keep_screen_on = false

# Umbrales de escalación del guardián de suspensión/batería en minutos.
# Cero significa «nunca».
hibernate_after_sleep_minutes_ac = 0
hibernate_after_sleep_minutes_dc = 120

# Acciones del botón de encendido y de tapa nativa por rama. El predeterminado
# del sistema significa «no gestionado»: no se escribe nada, los originales
# respaldados se restauran.
power_button_action_ac = "system_default"
power_button_action_dc = "system_default"
lid_action_ac = "system_default"
lid_action_dc = "system_default"

# Comportamiento de tapa personalizado (espacio de usuario, funciona mientras
# MiniBook Toolkit está en ejecución): system_default / do_nothing /
# cycle_modes / switch_mode / run_command / display_off. lid_custom_mode es
# el slug de modo para switch_mode, lid_custom_command el comando shell para
# run_command.
lid_custom_action = "system_default"
lid_custom_mode = "normal"
lid_custom_command = ""

# Qué filas de datos en vivo renderizan el panel y el widget. Todos los
# valores por defecto son true. Las filas detalladas de batería/GPU/memoria
# son solo del panel; el widget compacto mantiene deliberadamente un resumen
# menor de batería + CPU.
[display]
battery_percent = true
watts = true
time_remaining = true
cpu_load = true
cpu_freq = true
battery_details = true
gpu = true
memory = true
effective_state = true
hardware_telemetry = true

# Sincronización de ahorro de energía por modo. Valores por defecto mostrados;
# «none» significa que el modo nunca toca el ahorro de energía del sistema.
[modes.eco]
es_preference = "on"

[modes.normal]
es_preference = "none"

[modes.max]
es_preference = "off"

[windows]
eco_scheme = "..."
normal_scheme = "..."
max_scheme = "..."
# Ruta explícita opcional a ThrottleStop.exe cuando no está instalado en el
# layout de paquetes winget por usuario. Solo una anulación de detección;
# nunca empaquetado.
# throttlestop_path = "C:\\Tools\\ThrottleStop\\ThrottleStop.exe"
# Rellenado automáticamente mientras el modo agente o un comportamiento de
# tapa personalizado fuerza LIDACTION a cero, o una acción de tapa nativa
# gestionada está en vigor; los valores originales de tapa CA/batería por
# plan pendientes de restauración. Normalmente ausente/vacío.
# [windows.lid_backup]
# 05923c5a-.... = [1, 1]
# La misma idea para la acción gestionada del botón de encendido.
# [windows.power_button_backup]
# 05923c5a-.... = [4, 1]
# Y para las escrituras persistentes de timeout de suspensión del modo agente.
# [windows.agent_sleep_backup]
# 05923c5a-.... = [900, 600]
# Valores RTCWAKE CA/batería originales por plan mientras el guardián de
# suspensión necesita temporizadores de activación normales. Normalmente
# ausente/vacío.
# [windows.rtcwake_backup]
# 05923c5a-.... = [1, 0]
# Estado del perfil de frecuencia de pantalla, gestionado por Ajustes →
# Pantalla y normalmente ausente. boot_hz = 60 reaplica la frecuencia
# confirmada solo al iniciar Toolkit — Windows también puede recordar el
# último modo de forma independiente.
# [display_unlock]
# installed_family = "factory"
# confirmed_rates = [60]
# boot_hz = 0
# Originales exactos previos a la escritura para correcciones de suspensión.
# Estos campos los gestiona el protocolo UI/auxiliar y normalmente están
# ausentes. El par AoAc distingue «no existe copia de seguridad» de
# «el valor de registro no existía originalmente».
# remediation_hibernate_original_enabled = false
# remediation_fast_startup_original_enabled = true
# remediation_aoac_original_present = true
# remediation_aoac_original_value = 0

[hooks]
on_eco = "C:\\Tools\\quiet-profile.cmd"
on_normal = ""
on_max = "C:\\Tools\\cooling-profile.cmd high"
```

Los hooks son comandos shell personalizados opcionales ejecutados tras un cambio de modo exitoso. Son el punto de extensión para utilidades OEM o herramientas avanzadas. En Windows la shell del hook se inicia con `CREATE_NO_WINDOW`, así que un hook no abre una ventana de consola parpadeante. (El acceso a hardware en el propio MiniBook Toolkit existe solo mediante el servicio de hardware separado y explícitamente consentido de la ronda 9 descrito abajo — nunca mediante hooks, nunca sin elevación, nunca silenciosamente.)

El TOML inválido no se ignora silenciosamente: se aparta como `config.toml.bad` y se usan los valores por defecto.

### Usar hooks con ThrottleStop

El compañero descrito arriba cubre el caso común — hacer que una instalación existente de ThrottleStop inicie invisiblemente. La orquestación de procesos dependiente del modo sigue disponible mediante hooks si se desea: instale ThrottleStop usted mismo, mantenga su configuración en su propio `ThrottleStop.ini` y deje que MiniBook Toolkit inicie o detenga esa instalación separada al cambiar de modo.

Ejemplo (adapte la ruta y elija los modos usted mismo):

```toml
[hooks]
# Iniciar la instalación separada de ThrottleStop del usuario al elegir Eco.
on_eco = "start \"\" \"C:\\Tools\\ThrottleStop\\ThrottleStop.exe\""

# Detenerla en los otros modos. `exit /b 0` convierte un proceso ya ausente
# en no-op en lugar de error de hook.
on_normal = "taskkill /IM ThrottleStop.exe /F >nul 2>&1 & exit /b 0"
on_max = "taskkill /IM ThrottleStop.exe /F >nul 2>&1 & exit /b 0"
```

Notas:

- Esto es solo un ejemplo de orquestación de procesos, no un perfil térmico o de voltaje recomendado.
- Los hooks se ejecutan sin privilegios como el propio MiniBook Toolkit. Iniciar o matar un ThrottleStop elevado desde un hook está limitado por los derechos de Windows; el auxiliar elevado consentido del compañero existe precisamente por este límite. Para elevación desatendida use las instrucciones oficiales del Programador de tareas fuera de MiniBook Toolkit.

## Servicio de control de hardware (arquitectura de la ronda 9, despliegue endurecido de la ronda 11)

La ronda 9 añade una capa de control de hardware opcional y de consentimiento estricto para el Chuwi MiniBook X (Intel U300). Existe como un servicio privilegiado de Windows separado, arquitectónicamente aislado de la app de bandeja:

```
UI de bandeja sin privilegios  →  named pipe con ACL (estricto protocolo de lista blanca versionado)
                               →  servicio minibook-toolkit-hw  →  controlador PawnIO firmado  →  EC / MSR
```

Propiedades de seguridad, impuestas en el código en lugar de en la documentación:

- **Ningún acceso arbitrario a hardware cruza la pipe.** El protocolo es una lista blanca fija de operaciones versionadas con framing estricto de longitud limitada; la DACL de la pipe otorga acceso completo a SYSTEM/Administradores y lectura/escritura a usuarios locales autenticados, los clientes remotos son rechazados. La entrada malformada cierra la conexión.
- **Solo se cargan módulos PawnIO upstream fijados por hash y verificados por firma.** La verificación de firma impuesta por el controlador fue probada negativamente en vivo: un blob de módulo con un solo bit volteado es rechazado con `STATUS_INVALID_SIGNATURE (0xC000A000)`.
- **El arranque de prerrequisitos es explícito, fijado y de un solo consentimiento.** Al pulsar Deploy primero se descargan en el proceso sin privilegios exactamente dos artefactos upstream fijados — el instalador de PawnIO 2.2.0 y el archivo de módulos firmados 0.2.12 —, se verifican sus hashes SHA-256 y solo se extraen `IntelMSR.bin`, `LpcACPIEC.bin` y el aviso upstream `COPYING`. Después, una sola petición UAC ejecuta una operación auxiliar cerrada que trata el directorio de staging local del usuario como entrada hostil, revalida cada byte, instala PawnIO solo si el servicio del controlador está ausente, nunca actualiza/degrada/repara/elimina una instalación existente de PawnIO, escribe copias endurecidas de los módulos y despliega el servicio. PawnIO se trata como un controlador de kernel compartido y tampoco se elimina después por MiniBook Toolkit. Las URL y hashes exactos son constantes en `src/hwbootstrap.rs`; la finalización se verifica independientemente mediante el estado SCM, la identidad exacta de servicio/protocolo, los hashes finales de los módulos y un roundtrip de capacidades, no confiando en la salida del helper.
- **Los límites de potencia RAPL** (PL1/PL2/ventana por modo configurables por el usuario) implementan captura de línea base de fábrica una vez antes de cualquier escritura, verificación por relectura de cada escritura, rechazo ante conflicto con escritores ajenos (las escrituras se rechazan completamente mientras ThrottleStop se ejecuta), retorno verificado a fábrica al restablecer/desactivar y reverificación post-reanudación. La evidencia de línea base dañada desactiva las escrituras en lugar de sobrescribir.
- **El control del ventilador** (clases de política Auto/Quiet/Balanced/Performance — el ciclo de trabajo crudo no es representable en ningún lugar por encima del controlador) implementa la arquitectura de propiedad completa: marcador de propiedad create-new duradero escrito antes de la primera escritura de hardware, read-modify-write de exactamente un bit de control, escrituras de ciclo de trabajo limitadas al conjunto validado (cero o 20–88, calificado en vivo en la ronda 13), rampa limitada +2/−1 que nunca entra en el rango bajo no validado, anulación de emergencia térmica guiada por la temperatura independiente del paquete MSR (nunca un solo byte EC), escrituras verificadas por relectura, detección de escritores ajenos con liberación en lugar de lucha, liberación fail-closed por pérdida de sensor o violación de invariante, liberación idempotente limitada con evidencia `release_pending`, reconciliación de estado huérfano al inicio y un flujo de recuperación controlada explícitamente confirmado por el usuario cuando hay propiedad ajena. Las transiciones de energía liberan antes de la suspensión en el presupuesto del evento de energía y reverifican tras la reanudación.
- **Defensa escalonada bajo el controlador:** la ruta de escritura EC del lado del servicio incluye en lista blanca exactamente dos registros sin importar lo que cualquier capa superior solicite; la ruta de escritura MSR incluye exactamente uno.
- **Endurecimiento de despliegue de la ronda 11:** el Service Control Manager nunca ejecuta la copia dentro del directorio de la app escribible por el usuario. El despliegue pone en staging la imagen de ejecución en `%ProgramData%\minibook-toolkit\bin\minibook-toolkit-hw.exe`, apunta el registro del servicio allí, elimina la imagen de ejecución de vuelta en la eliminación consentida del servicio, y se niega a desplegar cuando un registro anterior no eliminable dejaría dos brokers compitiendo por el mismo hardware.
- **La retroiluminación del teclado es un negativo honesto:** la investigación estableció que el control vive en memoria interna I2EC verificada solo en la plataforma hermana N150, que incluso la observación de solo lectura requiere escrituras de configuración SuperIO, y que el módulo firmado de fábrica que las permite es demasiado amplio para producción. La capacidad reporta `NotProbed` con razón en lugar de fingir soporte.

**Fallback offline/manual de artefactos.** La descarga es explícita, pero no tiene que hacerla necesariamente la propia app. Si GitHub no es accesible desde la máquina, descarga los archivos fijados exactos en otro lugar, verifica los hashes de `src/hwbootstrap.rs`, colócalos como `PawnIO_setup.exe` y `release_0_2_12.zip` en `%TEMP%\minibook-toolkit-pawnio-bootstrap` y después pulsa Deploy. Los archivos de caché con hash correcto se reutilizan; las diferencias se eliminan o se rechazan. Si PawnIO ya está instalado, el archivo del instalador no es necesario.

**Límite de validación de 0.18.0.** El bootstrap de un solo UAC se validó en vivo como reparación/actualización en un U300 que ya tenía PawnIO 2.x: el instalador fijado correctamente no se ejecutó, los hashes finales de los módulos coincidieron, el binario del servicio fue reemplazado por 0.18.0 y la verificación SCM/módulos/IPC pasó. Una primera instalación en una máquina totalmente sin PawnIO sigue siendo la única rama no probada.

**Estado de validación, honestamente:** la ruta de hardware privilegiada fue validada en vivo en el MiniBook X antes del cambio de marca; la matriz de evidencia completa está en `docs/HW_VALIDATION_VERDICT.md`. La imposición de firma de PawnIO, la telemetría MSR, la escritura/relectura/restauración RAPL, el rechazo de conflicto con ThrottleStop, las lecturas EC, el ciclo de vida del servicio y la mecánica de propiedad/rampa/liberación del ventilador pasaron la validación controlada en hardware. El control sostenido del ventilador es verazmente **parcial/disputado por la plataforma**: cuando el firmware de gestión térmica retomó el control durante la validación, el controlador correctamente se negó a luchar, liberó la propiedad, verificó el control automático y reportó el evento. La ronda 11 cambió la identidad y la ruta de despliegue del servicio. La cadena renombrada de instalación/actualización/desinstalación fue luego validada empíricamente en la máquina de producción (ronda 25, evidencia en `AGENT_LOG.md`): instalación silenciosa nueva, protección exacta de copias ajenas por coincidencia de ruta, terminación en actualización-sobre-en-ejecución con restauración de payload bit exacta, y desinstalación silenciosa con limpieza completa — todo pasó. Dos rutas permanecen honestamente sin probar: la migración desde el power-mode anterior (requiere una instalación pre-rebranding en staging que ya no existe en la máquina de validación) y la UX interactiva de las páginas del asistente.

## Limitaciones y problemas conocidos

- La detección de modo de Windows fuera de los tres planes `MiniBook Toolkit *` es una heurística de presentación. Hacer clic en un modo siempre ejecuta un cambio explícito.
- El modo agente, «mantener pantalla activa» y el apagado inmediato de pantalla están implementados para Windows. En Linux los interruptores persisten pero actualmente no tienen efecto; los bloqueos inhibidores de logind son la implementación futura natural.
- La ruta física de cierre de tapa no puede probarse remotamente: cerrar la tapa requiere a alguien junto a la máquina. Lo que la ronda 7 prueba es la cadena completa hasta la pulsación física: registro exitoso en `GUID_LIDSWITCH_STATE_CHANGE` al inicio, pruebas unitarias byte-exactas del parser de broadcast, acciones nativas por rama y resolución force-do-nothing aplicadas y releídas en todos los planes, y ciclos completos de copia de seguridad/restauración que devuelven cada plan — incluyendo uno ajeno no relacionado — a su estado original exacto (evidencia completa en `AGENT_LOG.md`). El comportamiento de tapa de extremo a extremo en sí sigue la semántica documentada de `powercfg`/notificaciones power-setting.
- `ES_AWAYMODE_REQUIRED` se establece sin error, pero su efecto real (convertir la suspensión iniciada externamente en operación con pantalla apagada) no puede verificarse sin dormir deliberadamente la máquina, lo que no es recuperable en una sesión remota.
- El botón físico de encendido no puede pulsarse en una sesión de validación remota. Lo que está probado es el valor `PBUTTONACTION` releído externamente para cada valor soportado en cada plan de MiniBook Toolkit; el comportamiento de una pulsación real sigue la semántica documentada de Windows, y la pulsación larga sigue siendo un force-off de firmware/EC independientemente de la configuración.
- La acción del botón de encendido, las acciones de tapa y el compañero de ThrottleStop son funciones de Windows; sus elementos de menú están desactivados en Linux. En Linux el botón de encendido y la tapa pertenecen a systemd-logind (`HandlePowerKey`/`HandleLidSwitch` en `/etc/systemd/logind.conf`), lo que requiere editar un archivo de configuración del sistema como root — deliberadamente fuera del alcance de espacio de usuario de esta utilidad.
- La lectura de vatios es una estimación de la tasa de carga/descarga del firmware de batería, no un medidor de potencia del sistema en vivo. Medido en la máquina de la ronda 7 (Windows 11 26H2, Intel U300): en CA el valor es telemetría del controlador de carga, actualizada escalonadamente solo cuando el registro de capacidad avanza — aproximadamente cada 15–30 s con carga de 7+ W, cada pocos minutos en la región lenta de batería llena — y no responde a la carga de CPU en CA en una ventana de estrés de 20 segundos. Una lectura cero o sin dirección significa «el firmware no reporta» y oculta la visualización en lugar de mostrar un cero engañoso. La ruta de descarga no pudo medirse remotamente (la máquina estaba en CA en cada observación); el manejo del signo sigue la semántica documentada y se basa en magnitud, así que cualquier convención de firmware se renderiza correctamente. La propia UI de ajustes lleva la forma abreviada de esta salvedad junto al interruptor.
- Una acción personalizada de la app al pulsar el botón de encendido es irrealizable en Windows actual: el experimento de la ronda 7 (documentado en `AGENT_LOG.md`, código fuente de la sonda conservado en `examples/displaystate_probe.rs`) mostró que las notificaciones `GUID_CONSOLE_DISPLAY_STATE` nunca se entregan, incluso cuando el estado de energía de la pantalla cambia, así que el mecanismo diseñado de «capturar la transición de apagado de pantalla» no tiene fuente de eventos disponible. El comportamiento de multipulsación o patrón de pulsaciones sigue siendo imposible como siempre.
- El mapeo de bits ini del compañero de ThrottleStop está verificado solo contra ThrottleStop 9.7 y debe revalidarse antes de usarse con otras versiones. Requiere un consentimiento UAC interactivo por ejecución y no puede operar desatendido. La autodetección cubre el layout de paquetes winget por usuario; otras ubicaciones de instalación necesitan `windows.throttlestop_path`.
- El guardián de suspensión/batería está implementado solo para Windows. Solo puede armar una escalada para una transición de suspensión que observe con MiniBook Toolkit en ejecución; la importación del registro de eventos puede reconstruir la historia pero no puede armar retroactivamente un temporizador. Los temporizadores de activación son mecanismos de plataforma de mejor esfuerzo, requieren que la política `RTCWAKE` del plan permita temporizadores normales, y no son garantías precisas de tiempo real.
- El único veto automático de preservación de trabajo del guardián es la entrada del usuario/evidencia de reanudación. Como se documentó arriba, no hay consulta global confiable documentada sin privilegios de trabajo activo; las descargas y los cálculos no continúan durante la hibernación, así que los usuarios de tareas desatendidas deberían poner el umbral correspondiente en cero.
- La precisión del consumo está limitada por la cuantización de capacidad y la cadencia de actualización del firmware de batería. Una sesión sin caída de capacidad medida se marca honestamente como ausencia de caída medida, no como consumo cero.
- Sleep Study es un informe inherente a Modern Standby y se espera que no esté disponible o esté vacío en la configuración S3 clásica de la máquina de validación. El informe Energy es un rastreo real corto de diagnóstico del kernel, mejor ejecutado en reposo; puede requerir un consentimiento UAC, y abrir el HTML resultante depende de la asociación de navegador de la máquina.
- Las escrituras de corrección de suspensión son acciones explícitas raras, no imposición continua. Cada una requiere un consentimiento UAC interactivo; la corrección de AoAc también requiere reinicio para el efecto. El rollback restaura el estado previo a la escritura registrado, pero no puede deshacer un reinicio que el usuario ya realizó.
- El consumo de batería con la máquina completamente apagada y la carga solo a 12 V son límites de hardware/plataforma, no defectos de software que MiniBook Toolkit pueda corregir.
- La validación de la ronda 8 es deliberadamente conservadora: parsers, reconstrucción del journal, decisiones, mapeo de copias de seguridad y serialización del auxiliar están probados unitariamente, y experimentos controlados tempranos validaron la cadena de evidencia de escalación de activación/hibernación. La prueba controlada final aprobada por el usuario del flujo terminado de corrección/rollback guiado por UI aún está pendiente; está documentada en `AGENT_LOG.md` en lugar de contarse silenciosamente como hecha.
- El control de hardware requiere un perfil Windows U300 soportado. Las pruebas en vivo cubrieron la adquisición y liberación de propiedad del ventilador, no el control sostenido garantizado contra intervención del firmware. Véase `docs/HW_VALIDATION_VERDICT.md`.
- El perfil de frecuencia de pantalla es solo Windows y está restringido al panel de fábrica reconocido del CHUWI MiniBook X (U300). Sus datos de registro `EDID_OVERRIDE` **sobreviven reinicios y la eliminación del programa** hasta que se eliminen desde Ajustes → Pantalla — reinstalar el toolkit y usar Remove sigue siendo la ruta de limpieza soportada. Los modos de pantalla son territorio de firmware/controlador: el toolkit verifica lo que escribe y ofrece una prueba protegida con retorno automático a 50 Hz, pero **no hay garantía de seguridad de hardware** — artefactos visibles significan: detener las pruebas, restaurar 50 Hz y eliminar el perfil.
- Una actualización de la app de bandeja no reemplaza la imagen en staging del servicio de hardware bajo `%ProgramData%`; las actualizaciones y eliminación del servicio son pasos consentidos separados en Ajustes → Hardware.
- Linux tiene cobertura de compilación pero no validación de ejecución en hardware en este workspace.
- La ruta de inicio automático tras inicio de sesión se crea y es inspeccionable, pero la validación completa de reinicio/inicio de sesión no fue parte de la prueba de la máquina de desarrollo salvo indicación expresa en `AGENT_LOG.md`.
- El widget flotante usa una ventana OpenGL (`glow`). Controladores OpenGL muy antiguos o rotos pueden impedir su apertura; la bandeja sigue siendo la interfaz principal. En esta combinación de Windows/winit, el tamaño y posición inicial de ventana solicitados mediante el builder de viewport se pierden en la creación; MiniBook Toolkit reaplica ambos tras el inicio, lo que está verificado empíricamente, pero puede interactuar con configuraciones DPI multimonitor inusuales.
- La sincronización de ahorro de energía escribe mediante la publicación de estado WNF no documentada. Es el mismo mecanismo que ejecuta la baldosa de configuración rápida y está probado en campo por G-Helper, pero Microsoft puede cambiarlo sin aviso; un fallo se registra y nunca rompe el cambio de modo en sí. El documentado `GetSystemPowerStatus` `SystemStatusFlag` no refleja la activación moderna del ahorro de energía con alimentación de CA (medido en la máquina de validación), así que el producto lee en su lugar el override del registro y el canal del kernel de estado efectivo.
- El efecto del ahorro de energía de Eco depende de la propia configuración de ahorro de energía de la máquina (peso de brillo, etc.); MiniBook Toolkit solo alterna el estado del sistema, no define lo que hace el ahorro de energía.
- La memoria en reposo medida en la máquina de validación Windows fue límite: 50,09 MiB de memoria privada (82,8 MiB de working set), apenas por encima del objetivo estricto del producto de 50 MiB, aunque la CPU en reposo se midió en cero. Esto está documentado transparentemente en `AGENT_LOG.md`.
- La accesibilidad es deliberadamente multicapa: el widget expone su árbol completo de controles a lectores de pantalla mediante accesskit (medido), mientras el panel desplegable y la ventana de ajustes son *viewports hijos* de egui para los que eframe 0.38 no inicializa en absoluto el adaptador de accesibilidad (`init_accesskit` solo se ejecuta para el viewport raíz — verificado en el código fuente del framework). Por tanto, cada función del panel y los ajustes está duplicada en el menú nativo de bandeja, que Windows renderiza accesible por sí mismo; los usuarios de lectores de pantalla no pierden funcionalidad, solo la presentación de ventana personalizada.
- Los planes de MiniBook Toolkit son copias de usuario fieles, no clones byte-idénticos de los planes de fábrica de Windows (el Equilibrado de fábrica, por ejemplo, mantiene un brillo diferente); un cambio externo a un plan ajeno se muestra honestamente como estado personalizado.

## Hoja de ruta

- Validación de ejecución en una o más distribuciones Linux.
- Notificaciones nativas opcionales de Windows para cambios fallidos.
- Validación de ejecución de la rama normal de escalación S3 y del rollback de corrección en la prueba controlada de energía aprobada por el usuario.
- Más idiomas de UI (la infraestructura de localización es dirigida por datos).

## Autor

Construido y mantenido por [geladons](https://github.com/geladons) como proyecto comunitario clean-room con licencia MIT — desarrollado iterativamente con agentes de IA y validado en un CHUWI MiniBook X real (U300); el journal completo de mediciones está en [`AGENT_LOG.md`](AGENT_LOG.md).

## Licencia

MIT. Véase [`LICENSE`](LICENSE).
