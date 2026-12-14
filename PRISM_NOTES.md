# PRISM_NOTES — формати Prism Launcher (зі знань, не звірено з локальною інсталяцією)

> Prism локально не встановлено; репозиторій не клоновано. Перед реалізацією імпортера звірити з реальним інстансом.

## 1. Розташування даних
| ОС | Data dir |
| --- | --- |
| Linux | `~/.local/share/PrismLauncher/` (Flatpak: `~/.var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher/`) |
| Windows | `%APPDATA%\PrismLauncher\` |
| macOS | `~/Library/Application Support/PrismLauncher/` |
| Portable | поруч із бінарником (`prismlauncher_portable.txt`) |

Структура кореня: `prismlauncher.cfg`, `accounts.json`, `instances/`, `assets/`, `libraries/`, `meta/`, `java/`, `icons/`, `mods/`, `themes/`, `logs/`, `metacache/`, `translations/`, `cache/`.

## 2. Assets і libraries (глобальні, спільні для інстансів)
- `assets/indexes/<assetIndexId>.json` — індекс асетів (напр. `12.json`, `pre-1.6.json`).
- `assets/objects/<2hex>/<sha1>` — вміст, де `<2hex>` = перші 2 символи SHA-1 (завантаження з `https://resources.download.minecraft.net/<2hex>/<sha1>`).
- `assets/virtual/legacy/<name>` — для старих версій (`virtual: true` в індексі).
- `libraries/<maven path>` — `group/with/slashes/artifact/version/artifact-version[-classifier].jar`, напр. `libraries/org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-linux.jar`.
- `libraries/` також містить `net/minecraft/client/<ver>/client-<ver>.jar` (Prism кладе клієнтський JAR туди; форма залежить від версії Prism).
- `meta/` — кеш `index.json` та `net.minecraft/<ver>.json`, `net.fabricmc.fabric-loader/…`, `org.lwjgl3/…` тощо (формат Prism Meta v1).

## 3. Структура інстансу
```
instances/
  instgroups.json            # {"formatVersion":"1","groups":{"<Group>":{"hidden":false,"instances":["<id>"]}}}
  <InstanceId>/
    instance.cfg
    mmc-pack.json
    patches/                 # опційні кастомні *.json (override компонентів)
    libraries/               # локальні jarmods/custom libs (опц.)
    jarmods/                 # опц.
    minecraft/ (або .minecraft/)   # game dir: mods/, config/, saves/, resourcepacks/, options.txt …
    .index/ (опційно)        # packwiz-style *.pw.toml
```
Імпорт має підтримати обидва імена game dir (`minecraft` та `.minecraft`).

## 4. `instance.cfg` (INI-подібний, ключ=значення, UTF-8; секція `[General]`)
```
[General]
InstanceType=OneSix
iconKey=default
name=My Instance
notes=
lastLaunchTime=1700000000000
lastTimePlayed=3600
totalTimePlayed=7200
```
Поширені ключі:
| Ключ | Тип | Примітка |
| --- | --- | --- |
| `InstanceType` | str | завжди `OneSix` |
| `name` | str | відображуване ім'я |
| `iconKey` | str | ключ у `icons/` |
| `notes` | str | `\n` екрануються |
| `lastLaunchTime` | int ms | epoch |
| `lastTimePlayed`, `totalTimePlayed` | int sec | |
| `ManagedPack` | bool | `true` для імпортованих Modrinth/CF/FTB/ATL |
| `ManagedPackType` | str | `modrinth` / `flame` / `atlauncher` / `technic` / `ftb` |
| `ManagedPackID`, `ManagedPackName`, `ManagedPackVersionID`, `ManagedPackVersionName` | str | |
| `JavaPath` | str | + `OverrideJavaLocation=true` |
| `OverrideJava`, `OverrideJavaLocation`, `OverrideJavaArgs` | bool | |
| `JvmArgs` | str | |
| `MinMemAlloc`, `MaxMemAlloc`, `PermGen` | int MiB | + `OverrideMemory=true` |
| `OverrideCommands`, `PreLaunchCommand`, `WrapperCommand`, `PostExitCommand` | bool/str | хуки |

Булеві — літерали `true`/`false`; відсутній ключ = значення за замовчуванням із глобального `prismlauncher.cfg`. Невідомі ключі зберігати (round-trip).

## 5. `mmc-pack.json`
```json
{
  "components": [
    { "cachedName": "LWJGL 3", "cachedVersion": "3.3.3", "cachedVolatile": true, "dependencyOnly": true,
      "uid": "org.lwjgl3", "version": "3.3.3" },
    { "cachedName": "Minecraft", "cachedRequires": [{"equals":"3.3.3","suggests":"3.3.3","uid":"org.lwjgl3"}],
      "cachedVersion": "1.20.4", "important": true, "uid": "net.minecraft", "version": "1.20.4" },
    { "cachedName": "Fabric Loader", "cachedRequires": [{"uid":"net.fabricmc.intermediary"}],
      "cachedVersion": "0.15.7", "uid": "net.fabricmc.fabric-loader", "version": "0.15.7" },
    { "cachedName": "Intermediary Mappings", "cachedRequires": [{"equals":"1.20.4","uid":"net.minecraft"}],
      "cachedVersion": "1.20.4", "cachedVolatile": true, "dependencyOnly": true,
      "uid": "net.fabricmc.intermediary", "version": "1.20.4" }
  ],
  "formatVersion": 1
}
```
Поля компонента: `uid` (обов'язкове), `version`, `cachedName`, `cachedVersion`, `cachedRequires`/`cachedConflicts` (`[{uid, equals?, suggests?}]`), `cachedVolatile`, `dependencyOnly`, `important`, `disabled`, `cachedRecommended`, `cachedLibraries`. Додатково кастомні: `"uid":"custom.jarmod"`-стиль через `patches/<uid>.json`.

Відомі `uid`:
| uid | Що |
| --- | --- |
| `net.minecraft` | Minecraft (`important:true`) |
| `org.lwjgl` / `org.lwjgl3` | LWJGL 2/3 (dependencyOnly) |
| `net.minecraftforge` | Forge (`requires` `net.minecraft equals`) |
| `net.neoforged` | NeoForge |
| `net.fabricmc.fabric-loader` + `net.fabricmc.intermediary` | Fabric |
| `org.quiltmc.quilt-loader` (+ `net.fabricmc.intermediary`) | Quilt |
| `com.mumfrey.liteloader` | LiteLoader |

`formatVersion` = `1`. Порядок `components` значущий (резолв патчів зверху вниз).

