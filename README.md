# Keyward

Keyward es un proyecto local-first de gestión de hosts y conexiones SSH para macOS y Apple Silicon. La vista de inventario permite añadir, buscar, editar y eliminar hosts locales y abrir sesiones SSH en pestañas.

## Conexiones SSH

Cada host se conecta con una **identidad**: al crearlo o editarlo, elige una. Los hosts que usaban el agente SSH o una clave suelta aparecen sin configurar hasta que les asignes una identidad.

En **Identidades**, guarda un nombre, un usuario de SSH y una contraseña o una clave privada. Puedes asignar la misma identidad a varios hosts. Al elegir un archivo de clave, Keyward importa una copia, así que sigue funcionando aunque muevas el original. Si la clave está cifrada, la sesión pide la frase de paso para desbloquearla. Contraseñas y claves se cifran en una bóveda local, separada de los metadatos en SQLite; la clave de la bóveda se guarda en el directorio de Keyward con permisos privados de tu cuenta. Puedes eliminar una identidad cuando ningún host la use; su secreto se borra de la bóveda y tu archivo original no se toca. Las entradas antiguas del Llavero no se modifican.

Si ya tenías una identidad en el Llavero, edítala y vuelve a escribir su contraseña o pulsa **Importar del Llavero…** una sola vez. La importación puede mostrar un permiso de macOS. Las conexiones con la identidad guardada en Keyward leen directamente la bóveda local.

La terminal de Keyward emula VT y muestra la shell que ejecuta el servidor. Si el servidor configura un prompt como Starship, se verá en la terminal integrada, salvo que el host tenga el prompt unificado.

Con los bloques de comandos o el prompt unificado, Keyward no pide un shell sino que ejecuta [un script](src/prompt.sh) que arranca tu shell de inicio de sesión: muestra el mensaje del día, omite la línea «Last login» y no modifica archivos del servidor (en `zsh` usa un directorio temporal que se borra solo).

### Apariencia

Hay cuatro temas: **Noche** (predeterminado), **Día**, **Nord** y **Gruvbox**. El tema predeterminado y el tamaño de texto se eligen en **Apariencia**, en la barra de la sesión, o con el clic derecho sobre la terminal. Cada host puede tener su propio tema, por ejemplo para distinguir producción. El tema define el fondo, el texto, el cursor, la selección y los 16 colores ANSI; los colores de la paleta de 256 o RGB que elija un programa se respetan.

La terminal numera las líneas en un margen (absolutas, relativas al cursor u ocultas, en **Apariencia → Números de línea**): una línea partida cuenta una vez y se marca con `↳`. La barra de la sesión muestra el total, la línea y columna del cursor, las líneas seleccionadas y el tamaño. La numeración sigue aunque el historial (10 000 filas) descarte las más antiguas y vuelve a empezar al limpiarlo; mientras un programa a pantalla completa como `vim` o `htop` ocupa la terminal, el margen queda vacío.

Cada comando se agrupa con su salida en un **bloque** (**Apariencia → Bloques de comandos**). La fila del comando muestra las líneas, la duración y el código de salida, y permite plegar o copiar la salida; un borde a la izquierda marca en rojo los que fallaron. ⌘↑ y ⌘↓ saltan entre comandos, la barra de la sesión permite plegar todo o ver solo los errores, y el clic derecho copia el comando o su salida. Para ello el shell remoto marca cada comando (OSC 133): Keyward lo configura al entrar, igual que el prompt unificado y con sus mismos límites, en `bash` 4.4 o posterior y `zsh` (`fish` 4 ya las envía). Se aplica desde la siguiente conexión, una vez detectado el sistema del host (nunca en Windows), y no alcanza a `sudo su` ni a un `ssh` anidado, cuya salida queda dentro del bloque que los abrió.

Sobre la terminal, la **cabecera del host** muestra CPU, memoria, disco y el ritmo de salida, plegada en una franja o completa (**Apariencia → Cabecera del host**, donde también se oculta). Las lecturas se toman cada 10 segundos en un canal aparte de la misma conexión, solo en servidores Linux, y corresponden siempre al host de la sesión, aunque dentro entres en otro con `ssh`. Con la cabecera oculta no se consulta nada.

**Prompt unificado**, al editar un host, muestra `usuario@equipo:carpeta$` en `bash` y `zsh` desde la siguiente conexión (en rojo para `root`). Un tema de prompt como Powerlevel10k sigue mandando, no llega a `sudo su` ni a un `ssh` anidado, y no debe activarse en equipos sin `sh`, como Windows o routers.

Keyward consulta `~/.ssh/known_hosts` en modo de solo lectura y guarda localmente las huellas que apruebes. Comprueba una huella nueva por un canal confiable antes de aceptarla. Las claves cambiadas y los certificados de servidor no admitidos bloquean la sesión. Si una clave cambió de forma legítima, la pantalla de bloqueo permite olvidar la huella que guardó Keyward, con confirmación; las entradas de `known_hosts` se borran con `ssh-keygen -R`. En **Sesiones**, ⌘W cierra la pestaña activa. Las contraseñas, las claves privadas y las frases de paso no se guardan en SQLite.

## Grupos y sistema

**Nuevo grupo** crea un grupo, aunque todavía no tenga hosts. Al abrirlo solo ves sus hosts y puedes renombrarlo o eliminarlo; al eliminarlo, sus hosts se conservan sin grupo. Los grupos no se anidan.

Tras el primer acceso correcto (por terminal o desde el monitor), Keyward ejecuta `uname -s && cat /etc/os-release || ver` en un canal aparte para mostrar el icono y el color del sistema. Se vuelve a detectar si cambias la dirección o el puerto.

## Menú contextual

Con el clic derecho (o ⌃ clic) tienes las acciones de cada elemento: en **Hosts**, conectar, editar, duplicar, asignar grupo, copiar y eliminar; en los grupos y tarjetas de **Monitor**, sus propias acciones; en **Sesiones**, copiar, pegar, seleccionar todo, limpiar el historial y gestionar pestañas. Se maneja también con las flechas, Intro y Escape.

En la terminal puedes seleccionar arrastrando, con doble clic (palabra) o triple clic (línea), y usar ⌘C, ⌘V y ⌘A.

## Monitor

La pantalla **Monitor** muestra CPU, memoria, swap, discos, carga, red y tiempo encendido de todos los hosts Linux, sin instalar nada en ellos. Solo consulta mientras está abierta: mantiene una conexión por host y lee cada 10 segundos.

No pide confirmaciones. Un host con una huella sin verificar necesita una primera conexión desde **Hosts**, y las claves con frase de paso no se pueden monitorizar. Si falla la red, reintenta cada 30 segundos; si se rechaza la clave del servidor o las credenciales, se detiene hasta que pulses **Reintentar**, para no provocar un bloqueo por intentos fallidos.

El inventario de OpenSSH, la apertura en Warp y la administración de claves SSH siguen pendientes.

## Desarrollo

Requiere Rust, Cargo y Xcode con el componente Metal Toolchain. Ejecuta `cargo run` para abrir la ventana inicial y `cargo test` para comprobar la persistencia local.

Para instalar o actualizar la app, ejecuta `./scripts/install-macos.sh`. Compila en release, firma `Keyward.app` de forma ad hoc (solo para uso local) y reemplaza la que haya en `/Applications`.

Los metadatos de los hosts se guardan en `~/Library/Application Support/Keyward/keyward.sqlite3`. La base almacena solo metadatos de conexión. Para probar la interfaz con una base separada, ejecuta `KEYWARD_DEV_DATA_DIR="$(mktemp -d)" cargo run`. Esta opción se aplica únicamente a compilaciones de desarrollo.

El plan y las decisiones pendientes se gestionan con `bd list`. Los issues viven en una base Dolt local; `.beads/issues.jsonl` es una exportación, no una copia completa de dicha base.
