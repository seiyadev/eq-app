# AGENTS.md

Guía para cualquier agente o persona que trabaje en `eq-app`, un ecualizador paramétrico nativo para macOS escrito en Rust.

## Reglas del proyecto

- **Ambigüedades:** pregunta antes de implementar. No elijas una interpretación en silencio.
- **Idioma:** código, nombres y mensajes de commit en inglés. Comentarios breves y concisos en español. Los textos de la interfaz viven en `app/src/i18n.rs`, en español e inglés; ninguno va suelto en el código.
- **Comentarios:** explican el porqué, no lo que el código ya dice.
- **Commits:** no agregues a Claude ni a ningún otro agente como coautor, ni líneas de "Generated with". Un commit por cambio lógico.
- **Repo local:** no agregues remotos ni hagas push sin que se pida.
- **Aprendizaje:** quien mantiene el proyecto está aprendiendo audio digital. Explica cada concepto nuevo con palabras simples.

## Principios de trabajo

Adaptados de [andrej-karpathy-skills](https://github.com/multica-ai/andrej-karpathy-skills) (MIT). Priorizan la cautela sobre la velocidad; en tareas triviales, usa tu criterio.

### 1. Piensa antes de programar
- Declara tus supuestos. Si dudas, pregunta.
- Si hay varias interpretaciones o un camino más simple, dilo.
- Si algo no está claro, detente y nombra qué confunde.

### 2. Simplicidad primero
- El mínimo código que resuelve el problema, nada especulativo.
- Sin funciones no pedidas, abstracciones de un solo uso ni configuración extra.
- Sin manejo de errores para escenarios imposibles.

### 3. Cambios quirúrgicos
- Toca solo lo necesario y respeta el estilo existente.
- No refactorices lo que no está roto. Si ves código muerto ajeno, menciónalo; no lo borres.
- Elimina solo lo que tus propios cambios dejaron sin uso.

### 4. Ejecución guiada por metas
- Convierte cada tarea en un criterio verificable y no la des por hecha hasta comprobarlo.
- Para corregir un error, primero un test que lo reproduzca.

## Arquitectura

El nombre visible es **eqApp**; paquete, archivos e identificador (`dev.seiyadev.eq-app`) usan `eq-app`.

- `driver/`: AudioServerPlugIn. Publica la salida virtual "eqApp", solo visible mientras la app vive. No procesa audio.
- `app/`: captura la salida virtual con un process tap (sin micrófono), aplica el EQ y reproduce en el dispositivo real. Contiene UI, espectro, presets y el buscador de perfiles de AutoEQ (`autoeq.rs`).
- `app/bundle/*.lproj`: textos que macOS muestra en nombre de la app (permiso de audio).
- `assets/`: logo original y sus versiones en vector; de ahí salen los íconos y el fondo del `.dmg`.
- `scripts/`: compilar, instalar y desinstalar.

## Reglas de audio en tiempo real

El hilo de audio tiene una fecha límite en cada ciclo; si no llega a tiempo, se oye un clic. Dentro de él:
- No reserves ni liberes memoria.
- No tomes locks, no hagas I/O ni escribas logs.
- Comparte datos con otros hilos mediante atómicos o estructuras lock-free.

El driver no puede llamar a la API cliente de Core Audio (`AudioObjectGetPropertyData`, etc.).

## Comandos

```sh
cargo test                        # tests
cargo clippy --all-targets        # lints
scripts/build-dmg.sh              # arma target/bundle/eq-app.dmg con app y driver
scripts/build-icons.sh            # genera los íconos desde assets/
scripts/build-driver.sh           # arma target/bundle/eq-app.driver
scripts/check-driver.sh           # lo prueba sin instalarlo
scripts/install-driver.sh         # instala el driver (pide contraseña)
scripts/uninstall-driver.sh       # lo quita (pide contraseña)
```
