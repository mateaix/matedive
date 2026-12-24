# Modos y controles

MateDive permanece en silencio hasta que se lo pides y te permite decidir exactamente cuánta autonomía tiene en cada tarea.

![Cápsula flotante y panel de Espacio de trabajo de MateDive](../../../public/screens/workspace-hud.png)

## Cuatro modos de operación

| Modo | ¿Actúa sobre el SO? | Compuerta de seguridad | Ideal para |
| :--- | :--- | :--- | :--- |
| **Dry-run** | No | Vista previa (`live = false`) | Inspeccionar planes y veredictos de seguridad sin tocar tu escritorio. Predeterminado en CLI/núcleo. |
| **Guide** | Nunca | Aplicada | Señalar, resaltar y guiar sin hacer clic por ti. |
| **Background** | App objetivo | Siempre aplicada | Actuar mediante Accesibilidad y eventos dirigidos sin robar el foco. |
| **Drive** | Ratón y teclado reales | Siempre aplicada | Control total del escritorio bajo compuertas de seguridad y toma de control instantánea. Predeterminado al iniciar el escritorio salvo restricción por política. |

## Cápsula flotante y panel de Espacio de trabajo

- **Cápsula de cristal ahumado superior central** — Barra de entrada mínima con progreso en vivo, botón de micrófono y controles superpuestos con paso de clic.
- **Cursor de IA independiente** — Vuelo Bézier fluido, ondas de clic, resaltado de objetivos y tarjetas guía `Step` / `Answer`.
- **Relleno seguro desde el historial** — Haz clic en una ejecución anterior en **Actividad** para copiarla al borrador de entrada sin enviarla automáticamente.
- **Atajos de teclado** — `Cmd/Ctrl + K` enfoca el campo de intención (preservando el `Ctrl + K` nativo de macOS dentro de campos de texto); `Esc` cancela la voz o contrae el panel inactivo, y `Esc ×2` siempre dispara la parada de emergencia.

## Preferencias de velocidad, dirección y toma de control

Abre **Configuración → Preferencias del asistente** para ajustar la respuesta y el control humano:

- **Velocidad del modelo** (`Fast` / `Default` / `Detailed`) — Ajuste global que regula la resolución de captura y el presupuesto de razonamiento en todas las rutas.
- **Escribir mientras trabaja** (`Automatic` / `Pause`) — En modo `Automatic`, hacer clic o escribir dentro del HUD redirige la tarea en curso sin pausarla; `Esc` **nunca** está exento y siempre detiene.
- **Velocidad del cursor de IA** (`Slow` / `Normal` / `Fast`) — Controla la cadencia del cursor y el retardo tras cada acción (`220ms` / `120ms` / `60ms`).
- **Sensibilidad de toma de control** (`Standard` / `Sensitive` / `Assistive`) — Configura el umbral multiplataforma de `InputArbiter` (`Standard`: 3 movimientos / 250ms, `Sensitive`: 2 movimientos / 250ms, `Assistive`: 3 movimientos y 48px / 500ms).
- **Borrar memoria de tareas** — Restablecimiento en un clic del historial, notas por aplicación y mensajes pausados cuando está inactivo.
