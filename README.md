# Keyward

Keyward es un proyecto local-first de gestión de hosts y conexiones SSH para macOS y Apple Silicon. La vista de inventario permite añadir, buscar, editar y eliminar hosts locales y abrir sesiones SSH en pestañas.

## Conexiones SSH

Cada host se conecta con una **identidad**: al crearlo o editarlo, elige una. Los hosts que usaban el agente SSH o una clave suelta aparecen sin configurar hasta que les asignes una identidad.

En **Identidades**, guarda un nombre, un usuario de SSH y una contraseña o una clave privada. Puedes asignar la misma identidad a varios hosts. Al elegir un archivo de clave, Keyward importa una copia, así que sigue funcionando aunque muevas el original. Si la clave está cifrada, la sesión pide la frase de paso para desbloquearla. Contraseñas y claves se cifran en una bóveda local, separada de los metadatos en SQLite; la clave de la bóveda se guarda en el directorio de Keyward con permisos privados de tu cuenta. Puedes eliminar una identidad cuando ningún host la use; su secreto se borra de la bóveda y tu archivo original no se toca. Las entradas antiguas del Llavero no se modifican.

Si ya tenías una identidad en el Llavero, edítala y vuelve a escribir su contraseña o pulsa **Importar del Llavero…** una sola vez. La importación puede mostrar un permiso de macOS. Las conexiones con la identidad guardada en Keyward leen directamente la bóveda local.

La terminal de Keyward emula VT y muestra la shell que ejecuta el servidor. Si el servidor configura un prompt como Starship, se verá en la terminal integrada.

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
